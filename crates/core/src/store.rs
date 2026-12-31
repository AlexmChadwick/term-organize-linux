//! JSON user data with one primary schedule per term and one primary degree plan.
//!
//! The Flatpak app writes under `~/.var/app/org.termorganize.TermOrganize/data/termorganize`
//! because that is `$XDG_DATA_HOME/termorganize` inside the sandbox. A native or AppImage
//! build uses `$XDG_DATA_HOME/termorganize` or `~/.local/share/termorganize`. When
//! `TERMORGANIZE_DATA` is unset, [`data_dir`] uses whichever of those already has
//! `user.json` (the newer file if both do).

use crate::merge;
use crate::model::{DegreePlan, UserData};
use crate::sync::{strip_device_fields, SyncedPreferences};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

pub const FLATPAK_APP_ID: &str = "org.termorganize.TermOrganize";
const LOCK_WAIT: Duration = Duration::from_secs(5);

pub fn flatpak_data_dir(home: &Path) -> PathBuf {
    home.join(".var/app")
        .join(FLATPAK_APP_ID)
        .join("data")
        .join("termorganize")
}

pub fn native_data_dir(home: Option<&Path>, xdg_data_home: Option<&Path>) -> PathBuf {
    if let Some(xdg) = xdg_data_home {
        return xdg.join("termorganize");
    }
    if let Some(home) = home {
        return home.join(".local/share/termorganize");
    }
    PathBuf::from("termorganize-data")
}

/// Pick the user-data directory. A location counts when it already contains `user.json`.
pub fn resolve_data_dir(home: Option<&Path>, xdg_data_home: Option<&Path>) -> PathBuf {
    let native = native_data_dir(home, xdg_data_home);
    let Some(home) = home else {
        return native;
    };
    let flatpak = flatpak_data_dir(home);
    match (user_file_mtime(&native), user_file_mtime(&flatpak)) {
        (Some(native_time), Some(flatpak_time)) if flatpak_time > native_time => flatpak,
        (None, Some(_)) => flatpak,
        _ => native,
    }
}

fn user_file_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir.join("user.json"))
        .and_then(|meta| meta.modified())
        .ok()
}

/// The directory this process loads from, saves to and monitors.
///
/// Chosen once. Resolving it again could switch to the other build's directory
/// as soon as its file became newer.
pub fn data_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(dir) = std::env::var("TERMORGANIZE_DATA") {
            return PathBuf::from(dir);
        }
        resolve_data_dir(
            env_path("HOME").as_deref(),
            env_path("XDG_DATA_HOME").as_deref(),
        )
    })
    .clone()
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// Every directory a native or Flatpak build can use for local data. These
/// files hold student details, so none of them can be a sync folder.
fn local_storage_dirs() -> Vec<PathBuf> {
    #[cfg(test)]
    if let Some(home) = TEST_HOME.with_borrow(Clone::clone) {
        return storage_dirs(Some(&home), &[]);
    }
    let xdg = ["XDG_DATA_HOME", "HOST_XDG_DATA_HOME"].map(env_path);
    storage_dirs(
        env_path("HOME").as_deref(),
        &xdg.into_iter().flatten().collect::<Vec<_>>(),
    )
}

fn storage_dirs(home: Option<&Path>, xdg: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = xdg
        .iter()
        .map(|dir| native_data_dir(None, Some(dir)))
        .collect();
    if let Some(home) = home {
        dirs.push(native_data_dir(Some(home), None));
        dirs.push(flatpak_data_dir(home));
    }
    dirs
}

pub fn user_path() -> PathBuf {
    data_dir().join("user.json")
}

pub fn load() -> UserData {
    load_user(&data_dir())
}

/// The file the app loaded, plus the SHA-256 and modification time of those bytes.
///
/// A later save treats the file as unchanged when the hash still matches. A newer
/// modification time with the same hash is the same file. A different `planRevisions`
/// map is an outside edit even before the hash is consulted.
#[derive(Clone, Debug)]
pub struct FileStamp {
    pub baseline: UserData,
    pub hash: String,
    pub mtime: Option<SystemTime>,
    /// The rename succeeded, but the directory could not be flushed.
    pub durability_warning: Option<&'static str>,
}

impl FileStamp {
    pub fn empty() -> Self {
        Self {
            baseline: UserData::default(),
            hash: String::new(),
            mtime: None,
            durability_warning: None,
        }
    }
}

pub fn load_stamped(dir: &Path) -> (UserData, FileStamp) {
    let stamp = read_stamp(dir);
    (stamp.baseline.clone(), stamp)
}

pub fn read_stamp(dir: &Path) -> FileStamp {
    load_with_warning(dir).0
}

/// A damaged primary stays in place and blocks writes. Only the app may
/// display the backup. Plan tools must still report a storage error.
pub fn load_with_warning(dir: &Path) -> (FileStamp, Option<&'static str>) {
    let Ok(disk) = inspect(dir) else {
        return (
            FileStamp::empty(),
            Some("Cannot read user.json. Changes may not be saved."),
        );
    };
    let mut stamp = FileStamp {
        baseline: disk.data.unwrap_or_default(),
        hash: disk.hash,
        mtime: disk.mtime,
        durability_warning: None,
    };
    if !disk.unreadable {
        return (stamp, None);
    }
    let backup = dir.join("user.json.bak");
    if let Some(data) = fs::read_to_string(&backup)
        .ok()
        .and_then(|text| parse_user_text(&backup, &text).ok())
    {
        stamp.baseline = data;
        return (stamp, Some("Cannot load user.json. Showing user.json.bak. Changes cannot be saved until user.json is repaired."));
    }
    (stamp, Some("Cannot load user.json or its backup. Changes cannot be saved until user.json is repaired."))
}

/// True when `user.json` changed since `stamp` was taken.
///
/// `planRevisions` differing from the loaded file is a change. So is a different
/// SHA-256. A newer modification time with the same hash is not: the bytes are
/// the file the app already loaded.
pub(crate) fn file_changed(
    stamp: &FileStamp,
    hash: &str,
    mtime: Option<SystemTime>,
    revisions: &BTreeMap<String, u64>,
) -> bool {
    if revisions != &stamp.baseline.plan_revisions {
        return true;
    }
    if hash == stamp.hash {
        let _ = mtime;
        return false;
    }
    let _ = mtime != stamp.mtime;
    true
}

pub fn load_user(dir: &Path) -> UserData {
    read_stamp(dir).baseline
}

/// Read `user.json` for a plan tool.
///
/// A missing file is an empty user. A file that exists but cannot be read,
/// is not JSON, or has a newer `version` than this build understands is an
/// error. Callers must not replace that file.
pub fn load_user_checked(dir: &Path) -> Result<UserData, String> {
    // The error can be returned to an MCP client. Only name the file.
    let name = Path::new("user.json");
    let text = match fs::read_to_string(dir.join(name)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UserData::default());
        }
        Err(error) => return Err(format!("user.json could not be read ({})", error.kind())),
    };
    parse_user_text(name, &text)
}

fn parse_user_text(path: &Path, text: &str) -> Result<UserData, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("{} is malformed JSON ({error})", path.display()))?;
    let mut data = parse_user_value(path, &value)?;
    // Local files only. Imports and sync folders must already have unique rows.
    merge::separate_shared_rows(&mut data);
    Ok(data)
}

fn parse_user_value(path: &Path, value: &Value) -> Result<UserData, String> {
    let Some(object) = value.as_object() else {
        return Err(format!(
            "{} is malformed JSON (expected an object)",
            path.display()
        ));
    };
    if let Some(version) = object.get("version") {
        let Some(version) = version.as_i64() else {
            return Err(format!(
                "{} is malformed JSON (version is not an integer)",
                path.display()
            ));
        };
        if version > i64::from(crate::model::USER_FILE_VERSION) {
            return Err(format!(
                "{} has unknown newer version {version}",
                path.display()
            ));
        }
        if version < 1 {
            return Err(format!(
                "{} has unsupported version {version}",
                path.display()
            ));
        }
    }
    // Legacy local files can predate version and planRevisions. A generic
    // object (even one with a version) must never displace the backup.
    if !object.contains_key("plans") && !object.contains_key("degreePlans") {
        return Err(format!("{} is not a user file", path.display()));
    }
    if object.get("preferences").is_some_and(|v| !v.is_object()) {
        return Err("Invalid preferences object".into());
    }
    // The model supplies absent UUIDs and tolerates non-list equivalences.
    // Neither fallback is safe for a file that may replace existing data.
    let mut ids = HashSet::new();
    for key in ["plans", "degreePlans"] {
        let Some(list) = object.get(key) else {
            continue;
        };
        let plans = list.as_array().ok_or_else(|| format!("Invalid {key}"))?;
        for plan in plans {
            let id = plan["id"]
                .as_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                .ok_or_else(|| format!("Invalid plan ID in {key}"))?;
            if id.is_nil() || !ids.insert(id) {
                return Err(format!("Empty or duplicate plan ID in {key}"));
            }
            if plan
                .get("courseEquivalences")
                .is_some_and(|v| !v.is_array())
            {
                return Err("Invalid courseEquivalences list".into());
            }
        }
    }
    let mut data = UserData::deserialize(value)
        .map_err(|_| format!("{} is malformed JSON (invalid user data)", path.display()))?;
    keep_one_primary(&mut data);
    Ok(data)
}

pub fn save(data: &UserData) -> Result<(), String> {
    save_user(&data_dir(), data)
}

/// Write `user.json` atomically, keep one rolling backup, and bump degree-plan revisions
/// whose contents changed since the file on disk.
pub fn save_user(dir: &Path, data: &UserData) -> Result<(), String> {
    let _lock = UserLock::acquire(dir)?;
    save_user_locked(dir, &mut data.clone())?.confirm()
}

pub(crate) fn save_user_locked(dir: &Path, data: &mut UserData) -> Result<Published, String> {
    let previous = load_user_checked(dir)?;
    keep_one_primary(data);
    bump_plan_revisions(data, &previous);
    Ok(commit_user(dir, data)?.1)
}

/// Save `local` into `dir`. When the file changed since `stamp`, plans edited on
/// only one side are combined. A plan edited on both sides keeps the copy on disk,
/// and the app's copy is stored as "<name> (edited in app)".
pub fn save_merging(
    dir: &Path,
    local: &UserData,
    stamp: &FileStamp,
) -> Result<(UserData, FileStamp), String> {
    let _lock = UserLock::acquire(dir)?;
    save_merging_locked(dir, local, stamp)
}

/// Reload an outside write, or merge it when the open window also has edits.
///
/// `None` means the bytes still match the stamp, so memory stays as it is.
/// `Some` is the data and stamp to adopt. A dirty window is merged into the file
/// before that pair is returned.
pub fn fold_external(
    dir: &Path,
    memory: &UserData,
    stamp: &FileStamp,
) -> Result<Option<(UserData, FileStamp)>, String> {
    let _lock = UserLock::acquire(dir)?;
    let disk = inspect(dir)?;
    if disk.unreadable {
        return Ok(None);
    }
    let changed = match &disk.data {
        None => !stamp.hash.is_empty(),
        Some(data) => file_changed(stamp, &disk.hash, disk.mtime, &data.plan_revisions),
    };
    if !changed {
        return Ok(None);
    }
    let Some(disk_data) = disk.data else {
        return Ok(Some((UserData::default(), FileStamp::empty())));
    };
    if memory == &stamp.baseline {
        return Ok(Some((
            disk_data.clone(),
            FileStamp {
                baseline: disk_data,
                hash: disk.hash,
                mtime: disk.mtime,
                durability_warning: None,
            },
        )));
    }
    save_merging_locked(dir, memory, stamp).map(Some)
}

fn save_merging_locked(
    dir: &Path,
    local: &UserData,
    stamp: &FileStamp,
) -> Result<(UserData, FileStamp), String> {
    let disk = inspect(dir)?;
    if disk.unreadable {
        return Err("user.json on disk is not valid JSON, so it was left unchanged".into());
    }
    let mut data = match &disk.data {
        Some(previous) if file_changed(stamp, &disk.hash, disk.mtime, &previous.plan_revisions) => {
            merge::merge(&stamp.baseline, local, previous)
        }
        _ => local.clone(),
    };
    keep_one_primary(&mut data);
    bump_plan_revisions(&mut data, &disk.data.unwrap_or_default());
    // Never retry the whole transaction after publication. The previous
    // primary is already the backup, even when directory sync failed.
    let (bytes, published) = commit_user(dir, &data)?;
    Ok((
        data.clone(),
        FileStamp {
            baseline: data,
            hash: sha256_hex(&bytes),
            mtime: file_mtime(&dir.join("user.json")),
            durability_warning: published.warning,
        },
    ))
}

struct DiskFile {
    hash: String,
    mtime: Option<SystemTime>,
    data: Option<UserData>,
    unreadable: bool,
}

fn inspect(dir: &Path) -> Result<DiskFile, String> {
    let path = dir.join("user.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(DiskFile {
                hash: String::new(),
                mtime: None,
                data: None,
                unreadable: false,
            })
        }
        Err(error) => return Err(error.to_string()),
    };
    let hash = sha256_hex(&bytes);
    let mtime = file_mtime(&path);
    let data = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| parse_user_text(&path, text).ok());
    Ok(DiskFile {
        hash,
        mtime,
        unreadable: data.is_none(),
        data,
    })
}

#[cfg(test)]
thread_local! {
    static UNSUPPORTED_BACKUP_LINK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_PRIMARY_STAGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_PRIMARY_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_PRIMARY_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TEST_HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[derive(Debug)]
pub(crate) struct Published {
    pub(crate) warning: Option<&'static str>,
}

impl Published {
    fn flush(dir: &Path, _name: &str) -> Self {
        let sync = || {
            #[cfg(test)]
            if _name == "user.json" && FAIL_PRIMARY_SYNC.replace(false) {
                return Err(io::Error::other("injected directory sync failure"));
            }
            fs::File::open(dir)?.sync_all()
        };
        Self {
            warning: sync().err().map(|_| {
                "File replaced, but the directory could not be synced. Changes may be lost after a crash."
            }),
        }
    }

    fn confirm(self) -> Result<(), String> {
        match self.warning {
            Some(message) => Err(message.into()),
            None => Ok(()),
        }
    }
}

/// A private file in the destination directory, ready for atomic rename.
struct StagedFile {
    path: PathBuf,
}

impl StagedFile {
    fn write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<Self> {
        let path = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let staged = Self { path };
        #[cfg(test)]
        if (name == "user.json" || name == EXPORT_STAGE) && FAIL_PRIMARY_STAGE.replace(false) {
            file.write_all(&bytes[..bytes.len() / 2])?;
            return Err(io::Error::other("injected partial write"));
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(staged)
    }

    fn publish(mut self, dir: &Path, name: &str) -> io::Result<Published> {
        #[cfg(test)]
        if name == "user.json" && FAIL_PRIMARY_RENAME.replace(false) {
            return Err(io::Error::other("injected primary rename failure"));
        }
        fs::rename(&self.path, dir.join(name))?;
        self.path.clear();
        Ok(Published::flush(dir, name))
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn atomic_write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<Published> {
    StagedFile::write(dir, name, bytes)?.publish(dir, name)
}

const EXPORT_STAGE: &str = "termorganize-export";

/// Replace an export atomically with a file only this account can read.
/// A link keeps pointing at its target, and a failure keeps the old export.
pub fn write_private_export(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = match fs::canonicalize(path) {
        Ok(target) if !target.is_file() => {
            return Err(io::Error::other("expected a regular file"));
        }
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(error) => return Err(error),
    };
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let mut staged = StagedFile::write(dir, EXPORT_STAGE, bytes)?;
    fs::rename(&staged.path, &target)?;
    staged.path.clear();
    Ok(())
}

fn link_backup(backup: &Path, saved: &Path) -> io::Result<()> {
    #[cfg(test)]
    if UNSUPPORTED_BACKUP_LINK.replace(false) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    fs::hard_link(backup, saved)
}

/// Prepare rollback before rotating either file, while a copy can still fail safely.
fn stage_rollback(dir: &Path, backup: &Path) -> io::Result<Option<StagedFile>> {
    let path = dir.join(format!(".user.json.bak.{}.rollback", uuid::Uuid::new_v4()));
    let Err(error) = link_backup(backup, &path) else {
        return Ok(Some(StagedFile { path }));
    };
    match error.kind() {
        io::ErrorKind::NotFound => Ok(None),
        // Some filesystems reject hard links with EPERM instead of EOPNOTSUPP.
        io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied => {
            match fs::symlink_metadata(backup) {
                Ok(meta) if meta.is_file() => {
                    StagedFile::write(dir, "user.json.bak", &fs::read(backup)?).map(Some)
                }
                Ok(_) => Err(error),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        }
        _ => Err(error),
    }
}

fn publish_with_backup(
    dir: &Path,
    staged: StagedFile,
    previous: &[u8],
) -> Result<Published, String> {
    let backup = dir.join("user.json.bak");
    let replacement =
        StagedFile::write(dir, "user.json.bak", previous).map_err(|error| error.to_string())?;
    let saved = stage_rollback(dir, &backup).map_err(|e| e.to_string())?;
    let rotated = replacement
        .publish(dir, "user.json.bak")
        .map_err(|e| e.to_string())?;
    let result = rotated
        .confirm()
        .and_then(|()| staged.publish(dir, "user.json").map_err(|e| e.to_string()));
    if let Err(error) = result {
        let restore = if let Some(mut saved) = saved {
            // Leave the recovery file in place if even the restore rename fails.
            fs::rename(std::mem::take(&mut saved.path), &backup)
        } else {
            fs::remove_file(&backup)
        };
        restore.map_err(|e| format!("{error}. Could not restore the backup ({e})"))?;
        Published::flush(dir, "user.json.bak").confirm()?;
        return Err(error);
    }
    result
}

fn commit_user(dir: &Path, data: &UserData) -> Result<(Vec<u8>, Published), String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(data).map_err(|error| error.to_string())?;
    // Two valid inputs can still produce an invalid merge, for example if a
    // schedule and a degree plan on different devices share an ID. Check the
    // result before rotating the backup or publishing an unreadable primary.
    parse_snapshot(&text, true)?;
    let bytes = text.into_bytes();
    let path = dir.join("user.json");
    let previous = match fs::read(&path) {
        Ok(previous) if previous == bytes => {
            return Ok((bytes, Published::flush(dir, "user.json")));
        }
        Ok(previous) => Some(previous),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let staged = StagedFile::write(dir, "user.json", &bytes).map_err(|e| e.to_string())?;
    let mut published = match previous {
        Some(previous) => publish_with_backup(dir, staged, &previous)?,
        None => staged
            .publish(dir, "user.json")
            .map_err(|e| e.to_string())?,
    };
    match fs::read(&path) {
        Ok(written) if written != bytes => {
            return Err("user.json changed while it was being saved".to_string());
        }
        Err(_) => published.warning = Some("File replaced, but user.json could not be verified."),
        Ok(_) => {}
    }
    Ok((bytes, published))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

pub fn plan_revision(data: &UserData, id: uuid::Uuid) -> u64 {
    recorded_revision(data.plan_revisions.get(&id.to_string()).copied())
}

/// A stored counter, or 1 when the plan has never been given one.
///
/// Plans created in the app before revisions were recorded have no `planRevisions`
/// entry (or a 0). Those are revision 1, on read and on an `expected_revision` check.
fn recorded_revision(stored: Option<u64>) -> u64 {
    stored.filter(|revision| *revision > 0).unwrap_or(1)
}

fn plan_body(plan: &DegreePlan) -> String {
    let mut copy = plan.clone();
    copy.updated_at = None;
    serde_json::to_string(&copy).unwrap_or_default()
}

fn bump_plan_revisions(data: &mut UserData, previous: &UserData) {
    let mut next = std::collections::BTreeMap::new();
    for plan in &data.degree_plans {
        let id = plan.id.to_string();
        let existed = previous.degree_plans.iter().any(|old| old.id == plan.id);
        // A new plan's first save is revision 1. A plan already on disk with no
        // counter is already revision 1, so the next edit becomes 2.
        let old_revision = if existed {
            recorded_revision(previous.plan_revisions.get(&id).copied())
        } else {
            0
        };
        let changed = match previous.degree_plans.iter().find(|old| old.id == plan.id) {
            None => true,
            Some(old) => plan_body(old) != plan_body(plan),
        };
        let revision = if changed {
            old_revision.saturating_add(1)
        } else {
            old_revision
        };
        if revision != 0 {
            next.insert(id, revision);
        }
    }
    data.plan_revisions = next;
}

/// Hold the same inode from the first read through publication. Closing the
/// descriptor releases the lock, including when a writer exits unexpectedly.
pub(crate) struct UserLock {
    _file: fs::File,
}

impl UserLock {
    pub(crate) fn acquire(dir: &Path) -> Result<Self, String> {
        Self::acquire_with_timeout(dir, LOCK_WAIT)
    }

    fn acquire_with_timeout(dir: &Path, limit: Duration) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join("user.json.lock"))
            .map_err(|e| e.to_string())?;
        let started = std::time::Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(fs::TryLockError::WouldBlock) => {
                    let remaining = limit.saturating_sub(started.elapsed());
                    if remaining.is_zero() {
                        return Err("Timed out waiting for user.json.lock".into());
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(20)));
                }
                Err(fs::TryLockError::Error(error)) => return Err(error.to_string()),
            }
        }
    }
}

pub fn keep_one_primary(data: &mut UserData) {
    crate::sync::ensure_one_primary_plans(&mut data.plans);
    let mut seen = false;
    for plan in &mut data.degree_plans {
        if plan.is_primary {
            if seen {
                plan.is_primary = false;
            } else {
                seen = true;
            }
        }
    }
}

pub fn export_json(data: &UserData, include_student: bool) -> String {
    let mut copy = data.clone();
    // A folder path can name the student, and it only applies to this device.
    copy.preferences.folder_sync_enabled = false;
    copy.preferences.folder_sync_path = None;
    if !include_student {
        for plan in &mut copy.degree_plans {
            strip_device_fields(plan);
        }
    }
    serde_json::to_string_pretty(&copy).unwrap_or_else(|_| "{}".into())
}

/// Replacing all user data requires a complete export. A partial object
/// would otherwise silently clear any collections omitted from the input.
pub fn import_snapshot(text: &str) -> Result<UserData, String> {
    parse_snapshot(text, true)
}

fn parse_snapshot(text: &str, replace_history: bool) -> Result<UserData, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let data = parse_user_value(Path::new("user.json"), &value)?;
    // Local decoding accepts legacy defaults. A replacement must supply
    // every field our exporter would write, even on individual course rows.
    let mut exported = serde_json::to_value(&data).map_err(|e| e.to_string())?;
    if !replace_history {
        // Folder sync always keeps the device's search history.
        if let Some(object) = exported.as_object_mut() {
            object.remove("searchHistory");
        }
    }
    require_export_fields(&value, &exported)?;
    validate_row_ids(&value, &data)?;
    Ok(data)
}

fn validate_row_ids(input: &Value, data: &UserData) -> Result<(), String> {
    // A degree row can be edited by ID alone, even across plans.
    let mut degree_ids = HashSet::new();
    for plan in &data.degree_plans {
        // Edits find a semester by ID within its plan.
        let mut term_ids = HashSet::new();
        if !(plan.terms.iter()).all(|term| !term.id.is_nil() && term_ids.insert(term.id)) {
            return Err("Empty or duplicate semester ID".into());
        }
        let planned = plan.terms.iter().flat_map(|term| &term.courses);
        for row in plan.completed.iter().chain(planned) {
            if row.id.is_nil() || !degree_ids.insert(row.id) {
                return Err("Empty or duplicate degree row ID".into());
            }
        }
    }
    // Schedule IDs are scoped to their plan. Inspect the supplied values
    // because the legacy decoder repairs empty or repeated IDs on load.
    for (index, plan) in data.plans.iter().enumerate() {
        for (position, row) in plan.courses.iter().enumerate() {
            let supplied = input["plans"][index]["courses"][position]["id"]
                .as_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok());
            if supplied != Some(row.id) {
                return Err("Empty or duplicate schedule row ID".into());
            }
        }
    }
    Ok(())
}

fn require_export_fields(input: &Value, exported: &Value) -> Result<(), String> {
    match exported {
        Value::Object(fields) => {
            for (key, field) in fields {
                let supplied = input
                    .get(key)
                    .ok_or_else(|| format!("Missing {key} in user data"))?;
                require_export_fields(supplied, field)?;
            }
        }
        Value::Array(rows) => {
            let supplied = input
                .as_array()
                .filter(|items| items.len() == rows.len())
                .ok_or("Invalid list in user data")?;
            for (item, row) in supplied.iter().zip(rows) {
                require_export_fields(item, row)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn import_json(text: &str) -> UserData {
    let mut data = UserData::from_json_lossy(text);
    keep_one_primary(&mut data);
    data
}

/// Never accept identity fields from a folder, even for a newly added plan.
fn folder_snapshot(text: &str, local: &UserData) -> Result<UserData, String> {
    let mut data = parse_snapshot(text, false)?;
    for plan in &mut data.degree_plans {
        strip_device_fields(plan);
        if let Some(mine) = local.degree_plans.iter().find(|p| p.id == plan.id) {
            plan.student_name.clone_from(&mine.student_name);
            plan.student_id.clone_from(&mine.student_id);
            plan.imported_from.clone_from(&mine.imported_from);
        }
    }
    data.preferences = SyncedPreferences::from_app(&data.preferences).applied(&local.preferences);
    data.search_history.clone_from(&local.search_history);
    Ok(data)
}

pub fn import_folder_json(text: &str, local: &UserData) -> UserData {
    folder_snapshot(text, local).unwrap_or_else(|_| local.clone())
}

pub const FOLDER_PATH_REQUIRED: &str = "Apply a folder path before turning on folder sync.";

fn sync_dir(data: &UserData) -> Result<Option<&Path>, String> {
    let prefs = &data.preferences;
    if !prefs.folder_sync_enabled {
        return Ok(None);
    }
    let path = prefs
        .folder_sync_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .ok_or(FOLDER_PATH_REQUIRED)?;
    Ok(Some(Path::new(path)))
}

/// The exact folder file this client has reconciled, including its absence.
/// An unobserved folder never authorizes a write.
#[derive(Clone, Debug, Default)]
pub struct FolderSync {
    observed: Option<FolderRevision>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct FolderRevision {
    directory: (u64, u64),
    hash: Option<String>,
}

/// Store only the two file digests and directory identity on this device.
/// A local save without a corresponding push leaves the previous pair in
/// place, so even a later folder write cannot hide an unpublished edit.
#[derive(serde::Serialize, serde::Deserialize)]
struct FolderCheckpoint {
    folder: FolderRevision,
    local_hash: Option<String>,
}

impl FolderCheckpoint {
    const FILE: &'static str = "folder-sync.json";

    fn read(dir: &Path) -> Result<Option<Self>, String> {
        match fs::read(dir.join(Self::FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| e.to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn save(dir: &Path, folder: &FolderRevision, local_hash: Option<String>) -> Result<(), String> {
        let checkpoint = Self {
            folder: folder.clone(),
            local_hash,
        };
        let bytes = serde_json::to_vec(&checkpoint).map_err(|e| e.to_string())?;
        atomic_write(dir, Self::FILE, &bytes)
            .map_err(|e| e.to_string())?
            .confirm()
    }
}

struct LockedFolder {
    _lock: fs::File,
    path: PathBuf,
    revision: FolderRevision,
    text: Option<String>,
}

const SEPARATE_FOLDER_REQUIRED: &str =
    "Choose a sync folder separate from the local data directory";

/// The nearest existing directory, by device and inode, and the path that
/// `create_dir_all` would add below it. Works before `dir` exists.
fn location(dir: &Path) -> Option<((u64, u64), PathBuf)> {
    let mut existing = std::env::current_dir().unwrap_or_default();
    let mut missing = PathBuf::new();
    for part in dir.components() {
        match part {
            Component::ParentDir => {
                if !missing.pop() {
                    existing.pop();
                }
            }
            Component::Normal(name) if missing.as_os_str().is_empty() => {
                match existing.join(name).canonicalize() {
                    Ok(path) => existing = path,
                    Err(_) => missing.push(name),
                }
            }
            Component::Normal(name) => missing.push(name),
            Component::RootDir => existing = PathBuf::from("/"),
            Component::CurDir | Component::Prefix(_) => {}
        }
    }
    let meta = fs::metadata(existing).ok()?;
    Some(((meta.dev(), meta.ino()), missing))
}

impl LockedFolder {
    fn open(local_dir: &Path, dir: &Path) -> Result<Self, String> {
        let others = local_storage_dirs();
        // Reject a reserved directory before creating it.
        if let Some(wanted) = location(dir) {
            if std::iter::once(local_dir)
                .chain(others.iter().map(PathBuf::as_path))
                .any(|reserved| location(reserved).as_ref() == Some(&wanted))
            {
                return Err(SEPARATE_FOLDER_REQUIRED.into());
            }
        }
        fs::create_dir_all(local_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // Check the opened directory too, in case the path changed meanwhile.
        let local = fs::metadata(local_dir).map_err(|e| e.to_string())?;
        let lock = fs::File::open(dir).map_err(|e| e.to_string())?;
        let folder = lock.metadata().map_err(|e| e.to_string())?;
        let directory = (folder.dev(), folder.ino());
        let reserved = others.iter().filter_map(|dir| fs::metadata(dir).ok());
        if std::iter::once(local)
            .chain(reserved)
            .any(|meta| directory == (meta.dev(), meta.ino()))
        {
            return Err(SEPARATE_FOLDER_REQUIRED.into());
        }
        // Lock the directory, since replacing user.json changes its inode.
        // Keep all reads and renames relative to the checked directory even
        // if the configured symlink or mount is redirected during a save.
        lock.try_lock().map_err(|e| e.to_string())?;
        let path = PathBuf::from(format!("/proc/self/fd/{}", lock.as_raw_fd()));
        let file = path.join("user.json");
        let text = match fs::symlink_metadata(&file) {
            Ok(meta) if !meta.is_file() => return Err("Expected a regular user.json file".into()),
            Ok(_) => Some(fs::read_to_string(file).map_err(|e| e.to_string())?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        let hash = text.as_ref().map(|s| sha256_hex(s.as_bytes()));
        Ok(Self {
            _lock: lock,
            path,
            revision: FolderRevision { directory, hash },
            text,
        })
    }
}

impl FolderSync {
    /// Stage the proposed settings without writing either file. On a new
    /// connection there is no common baseline, so keep both sides' plans.
    pub fn configure(
        local_dir: &Path,
        local: &UserData,
        enabled: bool,
        path: Option<String>,
    ) -> Result<(Self, UserData), String> {
        let mut next = local.clone();
        next.preferences.folder_sync_enabled = enabled;
        next.preferences.folder_sync_path = path.filter(|p| !p.trim().is_empty());
        if enabled && next.preferences.folder_sync_path.is_none() {
            return Err(FOLDER_PATH_REQUIRED.into());
        }
        let mut sync = Self::default();
        if !enabled && next.preferences.folder_sync_path == local.preferences.folder_sync_path {
            return Ok((sync, next));
        }
        if let Some(dir) = next.preferences.folder_sync_path.as_deref() {
            let folder = LockedFolder::open(local_dir, Path::new(dir))?;
            if enabled {
                if let Some(text) = &folder.text {
                    let incoming = folder_snapshot(text, &next)?;
                    next = merge::merge(&UserData::default(), &next, &incoming);
                    next.preferences = incoming.preferences;
                    next.search_history = incoming.search_history;
                    keep_one_primary(&mut next);
                }
                sync.observed = Some(folder.revision);
            }
        }
        Ok((sync, next))
    }

    /// Read the initial revision before any startup save changes local time.
    pub fn pull(
        &mut self,
        local_dir: &Path,
        local: &UserData,
        stamp: &FileStamp,
    ) -> Result<Option<UserData>, String> {
        self.observed = None;
        let Some(dir) = sync_dir(local)? else {
            return Ok(None);
        };
        let folder = LockedFolder::open(local_dir, dir)?;
        let checkpoint = FolderCheckpoint::read(local_dir)?;
        let previous = checkpoint.as_ref();
        let mut incoming = folder
            .text
            .as_deref()
            .map(|text| folder_snapshot(text, local))
            .transpose()?;
        if previous
            .is_some_and(|p| p.folder.directory != folder.revision.directory || incoming.is_none())
        {
            // Do not silently follow a replaced folder or undo a deletion.
            return Ok(None);
        }
        if previous.is_some_and(|p| p.folder == folder.revision) {
            // Local-only writes are safe to publish, regardless of either clock.
            self.observed = Some(folder.revision);
            return Ok(None);
        }
        if let Some(data) = &mut incoming {
            data.plan_revisions.clone_from(&local.plan_revisions);
            if data != local {
                // A timestamp alone cannot distinguish a clean pull from a
                // conflict, including an interrupted first connection.
                if previous.is_some_and(|p| p.local_hash.as_ref() == Some(&stamp.hash))
                    && should_pull_folder(user_file_mtime(&folder.path), stamp.mtime)
                {
                    self.observed = Some(folder.revision);
                    return Ok(incoming);
                }
                return Ok(None);
            }
            FolderCheckpoint::save(local_dir, &folder.revision, Some(stamp.hash.clone()))?;
        }
        self.observed = Some(folder.revision);
        Ok(None)
    }

    pub fn needs_reconnect(&self, local: &UserData) -> bool {
        local.preferences.folder_sync_enabled && self.observed.is_none()
    }

    /// A proposed pull must not authorize a future overwrite until the app
    /// has saved it. Startup fixes or concurrent local edits still need a push.
    pub fn record_pull(
        &self,
        local_dir: &Path,
        mut incoming: UserData,
        saved: &FileStamp,
    ) -> Result<(), String> {
        let revision = self
            .observed
            .as_ref()
            .ok_or("No folder revision to record")?;
        incoming
            .plan_revisions
            .clone_from(&saved.baseline.plan_revisions);
        let hash = (incoming == saved.baseline).then(|| saved.hash.clone());
        FolderCheckpoint::save(local_dir, revision, hash)
    }

    /// Compare and replace under one lock. Only advance this client's
    /// revision once the rename has actually published the new bytes.
    pub fn push(&mut self, local_dir: &Path, data: &UserData) -> Result<(), String> {
        let Some(dir) = sync_dir(data)? else {
            return Ok(());
        };
        let mut folder = LockedFolder::open(local_dir, dir)?;
        if let Some(text) = &folder.text {
            parse_snapshot(text, false)?;
        }
        if self.observed.as_ref() != Some(&folder.revision) {
            return Err("The sync folder changed. Reconnect to merge the files.".into());
        }
        let mut shared = data.clone();
        for plan in &mut shared.degree_plans {
            strip_device_fields(plan);
        }
        shared.preferences =
            SyncedPreferences::from_app(&data.preferences).applied(&Default::default());
        shared.search_history.clear();
        let text = serde_json::to_string_pretty(&shared).map_err(|e| e.to_string())?;
        parse_snapshot(&text, false)?;
        let bytes = text.as_bytes();
        let local_hash = sha256_hex(&serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?);
        let published =
            atomic_write(&folder.path, "user.json", bytes).map_err(|e| e.to_string())?;
        folder.revision.hash = Some(sha256_hex(bytes));
        self.observed = Some(folder.revision.clone());
        published.confirm()?;
        FolderCheckpoint::save(local_dir, &folder.revision, Some(local_hash))
    }
}

/// Whether launch should pull the folder file: only when it has a modified time
/// and the local file has none or an older one. A missing or unreadable file
/// reports `None`, which never wins.
pub fn should_pull_folder(remote_time: Option<SystemTime>, local_time: Option<SystemTime>) -> bool {
    remote_time > local_time
}

/// The local user file keeps whole seconds (`JSONEncoder.iso8601` drops fractions).
pub fn round_trip_user_file(data: &UserData) -> Result<UserData, String> {
    let mut value = serde_json::to_value(data).map_err(|e| e.to_string())?;
    floor_user_dates(&mut value);
    let text = serde_json::to_string(&value).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

const INSTANT_KEYS: &[&str] = &[
    "createdAt",
    "updatedAt",
    "savedAt",
    "addedAt",
    "viewedAt",
    "lastCheckedAt",
    "lastNotifiedAt",
    "printedAt",
];

pub fn floor_user_dates(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                if key == "changedAt" {
                    if let Some(serde_json::Value::Object(times)) = map.get_mut(&key) {
                        let names: Vec<String> = times.keys().cloned().collect();
                        for name in names {
                            if let Some(seconds) = times.get(&name).and_then(|v| v.as_f64()) {
                                times.insert(name, serde_json::json!(seconds.floor()));
                            }
                        }
                    }
                }
                if INSTANT_KEYS.contains(&key.as_str()) {
                    if let Some(seconds) = map.get(&key).and_then(|v| v.as_f64()) {
                        map.insert(key.clone(), serde_json::json!(seconds.floor()));
                    }
                }
                if let Some(child) = map.get_mut(&key) {
                    floor_user_dates(child);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                floor_user_dates(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DegreePlan;
    use std::fs;
    use std::time::Duration;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termorganize-merge-{}-{}-{label}",
            std::process::id(),
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn degree(name: &str) -> DegreePlan {
        DegreePlan {
            name: name.to_string(),
            ..DegreePlan::default()
        }
    }

    fn student_plan(name: &str, student: Option<(&str, &str)>) -> DegreePlan {
        let mut plan = degree(name);
        plan.student_name = student.map(|(name, _)| name.to_string());
        plan.student_id = student.map(|(_, id)| id.to_string());
        plan
    }

    #[test]
    fn folder_import_keeps_local_student_info() {
        let ada = student_plan("Ada plan", Some(("Ada", "001")));
        let bob = student_plan("Bob plan", Some(("Bob", "002")));
        let folder_only = student_plan("Folder only", None);
        let local = UserData {
            degree_plans: vec![ada.clone(), bob.clone()],
            ..UserData::default()
        };
        let mut shared = local.clone();
        shared.degree_plans.push(folder_only.clone());
        let folder = export_json(&shared, false);
        let imported = import_folder_json(&folder, &local);
        let find = |id: &uuid::Uuid| {
            imported
                .degree_plans
                .iter()
                .find(|plan| plan.id == *id)
                .unwrap()
        };
        assert_eq!(find(&ada.id).student_name.as_deref(), Some("Ada"));
        assert_eq!(find(&ada.id).student_id.as_deref(), Some("001"));
        assert_eq!(find(&bob.id).student_name.as_deref(), Some("Bob"));
        assert_eq!(find(&bob.id).student_id.as_deref(), Some("002"));
        assert_eq!(find(&folder_only.id).student_name, None);
        assert_eq!(find(&folder_only.id).student_id, None);
    }

    #[test]
    fn folder_import_rejects_folder_student_info_when_local_has_none() {
        let mut plan = student_plan("Plan", Some(("Folder", "F-1")));
        let folder = export_json(
            &UserData {
                degree_plans: vec![plan.clone()],
                ..UserData::default()
            },
            true,
        );
        plan.student_name = None;
        plan.student_id = None;
        let local = UserData {
            degree_plans: vec![plan],
            ..UserData::default()
        };
        let imported = import_folder_json(&folder, &local);
        assert_eq!(imported.degree_plans[0].student_name, None);
        assert_eq!(imported.degree_plans[0].student_id, None);
    }

    #[test]
    fn folder_writes_are_atomic_and_private_even_with_export_opt_in() {
        let dir = temp_dir("sync-out");
        let mut sync = FolderSync::default();
        let folder = dir.join("shared");
        let path = folder.join("user.json");
        let mut data = UserData::default();
        data.add_degree_plan(student_plan("Plan", Some(("NAME_MARKER", "ID_MARKER"))));
        data.degree_plans[0].imported_from = Some("PDF_NAME_MARKER_ID_MARKER.pdf".into());
        data.search_history.push("PRIVATE_QUERY".into());
        data.preferences.include_student_in_export = true;
        data.preferences.folder_sync_path = Some(folder.display().to_string());
        sync.push(&dir, &data).unwrap();
        assert!(!folder.exists());
        data.preferences.folder_sync_enabled = true;
        save_user(&dir, &data).unwrap();
        assert!(sync.pull(&dir, &data, &read_stamp(&dir)).unwrap().is_none());
        sync.push(&dir, &data).unwrap();
        let first = fs::read_to_string(&path).unwrap();
        let local = fs::read_to_string(dir.join("user.json")).unwrap();
        let checkpoint = fs::read_to_string(dir.join(FolderCheckpoint::FILE)).unwrap();
        for key in [
            "studentName",
            "studentId",
            "importedFrom",
            "PDF_NAME_MARKER_ID_MARKER.pdf",
            "NAME_MARKER",
            "ID_MARKER",
            "PRIVATE_QUERY",
            "folderSyncPath",
        ] {
            assert!(!first.contains(key));
            assert!(!checkpoint.contains(key));
            assert!(local.contains(key));
        }
        assert!(
            !import_snapshot(&first)
                .unwrap()
                .preferences
                .include_student_in_export
        );
        assert!(export_json(&data, true).contains("ID_MARKER"));
        assert!(!export_json(&data, false).contains("ID_MARKER"));
        assert!(!export_json(&data, false).contains("importedFrom"));
        assert!(crate::sync::synced_form(&data.degree_plans[0])
            .imported_from
            .is_none());
        let old = dir.join("old");
        fs::hard_link(&path, &old).unwrap();
        data.degree_plans[0].name = "Edited".into();
        sync.push(&dir, &data).unwrap();
        assert_eq!(fs::read_to_string(old).unwrap(), first);
        assert_eq!(names(&load_user_checked(&folder).unwrap()), ["Edited"]);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(dir.join("user.json")).unwrap(), local);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn enabled_sync_cannot_silently_skip_a_missing_or_blank_folder() {
        let dir = temp_dir("no-folder");
        for path in [None, Some(String::new()), Some("  \t ".into())] {
            let mut local = UserData::default();
            let error = FolderSync::configure(&dir, &local, true, path.clone()).unwrap_err();
            assert_eq!(error, FOLDER_PATH_REQUIRED);
            local.preferences.folder_sync_enabled = true;
            local.preferences.folder_sync_path = path;
            let mut sync = FolderSync::default();
            assert_eq!(
                sync.pull(&dir, &local, &FileStamp::empty()).unwrap_err(),
                FOLDER_PATH_REQUIRED
            );
            assert_eq!(sync.push(&dir, &local).unwrap_err(), FOLDER_PATH_REQUIRED);
            let (mut off, disabled) = FolderSync::configure(&dir, &local, false, None).unwrap();
            assert!(!disabled.preferences.folder_sync_enabled);
            off.push(&dir, &disabled).unwrap();
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn applying_or_enabling_a_folder_merges_before_either_file_is_saved() {
        let dir = temp_dir("connect");
        let folder = dir.join("shared");
        let path = Some(folder.display().to_string());
        let mut remote = UserData::default();
        remote.add_degree_plan(degree("Remote"));
        remote.create_plan("Remote schedule", "202710");
        save_user(&folder, &remote).unwrap();
        let original = fs::read(folder.join("user.json")).unwrap();
        for already_enabled in [true, false] {
            let mut local = UserData::default();
            local.add_degree_plan(degree("Local"));
            local.create_plan("Local schedule", "202710");
            local.preferences.folder_sync_enabled = already_enabled;
            if !already_enabled {
                local.preferences.folder_sync_path = path.clone();
            }
            save_user(&dir, &local).unwrap();
            let stamp = read_stamp(&dir);
            set_mtime(&folder.join("user.json"), SystemTime::UNIX_EPOCH);
            let proposed = FolderSync::configure(&dir, &local, true, path.clone());
            let (mut sync, combined) = proposed.unwrap();
            assert_eq!(names(&combined), ["Remote", "Local"]);
            assert_eq!(combined.plans.len(), 2);
            assert_eq!(read_stamp(&dir).hash, stamp.hash);
            assert_eq!(fs::read(folder.join("user.json")).unwrap(), original);
            let (saved, _) = save_merging(&dir, &combined, &stamp).unwrap();
            sync.push(&dir, &saved).unwrap();
            assert_eq!(names(&load_user(&folder)), ["Remote", "Local"]);
            fs::write(folder.join("user.json"), &original).unwrap();
        }
        let empty = UserData::default();
        let (_, combined) = FolderSync::configure(&dir, &empty, true, path.clone()).unwrap();
        assert_eq!(names(&combined), ["Remote"]);
        fs::write(folder.join("user.json"), "{}").unwrap();
        let before = read_stamp(&dir);
        assert!(FolderSync::configure(&dir, &empty, true, path).is_err());
        assert_eq!(read_stamp(&dir).hash, before.hash);
        assert_eq!(fs::read(folder.join("user.json")).unwrap(), b"{}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn connecting_keeps_one_primary_schedule_per_term_and_one_degree_plan() {
        let dir = temp_dir("term-primaries");
        let folder = dir.join("shared");
        let mut remote = UserData::default();
        let fall = remote.create_plan("Shared fall", "202710");
        remote.add_degree_plan(degree("Shared degree"));
        save_user(&folder, &remote).unwrap();
        let mut local = UserData::default();
        let spring = local.create_plan("Local spring", "202730");
        let other_fall = local.create_plan("Local fall", "202710");
        local.add_degree_plan(degree("Local degree"));
        save_user(&dir, &local).unwrap();

        let check = |data: &UserData| {
            let schedules: Vec<_> = data.plans.iter().map(|p| (p.id, p.is_primary)).collect();
            assert_eq!(
                schedules,
                [(fall.id, true), (spring.id, true), (other_fall.id, false)]
            );
            let degrees: Vec<_> = data.degree_plans.iter().map(|p| p.is_primary).collect();
            assert_eq!(degrees, [true, false]);
        };
        let stamp = read_stamp(&dir);
        let (mut sync, combined) = FolderSync::configure(
            &dir,
            &stamp.baseline,
            true,
            Some(folder.display().to_string()),
        )
        .unwrap();
        check(&combined);
        let (saved, _) = save_merging(&dir, &combined, &stamp).unwrap();
        check(&saved);
        sync.push(&dir, &saved).unwrap();
        check(&load_user_checked(&dir).unwrap());
        check(&load_user_checked(&folder).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn conflicting_plan_kinds_cannot_publish_an_unreadable_merge() {
        let dir = temp_dir("id-collision");
        let folder = dir.join("shared");
        let mut local = UserData::default();
        save_user(&dir, &local).unwrap();
        let id = local.create_plan("Local", "202710").id;
        save_user(&dir, &local).unwrap();
        let stamp = read_stamp(&dir);
        let backup = fs::read(dir.join("user.json.bak")).unwrap();
        let mut remote = UserData::default();
        remote.add_degree_plan(DegreePlan {
            id,
            ..degree("Remote")
        });
        save_user(&folder, &remote).unwrap();
        let original = fs::read(folder.join("user.json")).unwrap();
        let path = Some(folder.display().to_string());
        let (mut sync, combined) = FolderSync::configure(&dir, &local, true, path).unwrap();
        assert!(save_merging(&dir, &combined, &stamp).is_err());
        assert!(sync.push(&dir, &combined).is_err());
        assert_eq!(read_stamp(&dir).hash, stamp.hash);
        assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), backup);
        assert_eq!(fs::read(folder.join("user.json")).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_clients_can_publish_only_one_edit_of_a_revision() {
        let dir = temp_dir("folder-race");
        let folder = dir.join("shared");
        let mut remote = UserData::default();
        remote.add_degree_plan(degree("Initial"));
        save_user(&folder, &remote).unwrap();
        let start = std::sync::Barrier::new(2);
        let clients = ["First", "Second"].map(|name| {
            let local = dir.join(name);
            let path = Some(folder.display().to_string());
            let (sync, mut data) =
                FolderSync::configure(&local, &UserData::default(), true, path).unwrap();
            data.degree_plans[0].name = name.into();
            (local, sync, data)
        });
        let winners = std::thread::scope(|scope| {
            let start = &start;
            let writers = clients.map(|(local, mut sync, data)| {
                scope.spawn(move || {
                    start.wait();
                    sync.push(&local, &data).ok().map(|_| names(&data))
                })
            });
            writers.map(|writer| writer.join().unwrap())
        });
        let winners: Vec<_> = winners.into_iter().flatten().collect();
        assert_eq!(winners, [names(&load_user_checked(&folder).unwrap())]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_folder_clients_cannot_overwrite_a_new_revision_or_deletion() {
        let dir = temp_dir("stale");
        let other = dir.join("other");
        let folder = dir.join("shared");
        let file = folder.join("user.json");
        let path = Some(folder.display().to_string());
        let local = UserData::default();
        let connect = |dir: &Path| FolderSync::configure(dir, &local, true, path.clone()).unwrap();
        let (mut first, mut data) = connect(&dir);
        let (mut second, stale) = connect(&other);
        data.add_degree_plan(degree("Initial"));
        first.push(&dir, &data).unwrap();
        assert!(second.push(&other, &stale).is_err());

        let (mut second, mut stale) = connect(&other);
        let time = file_mtime(&file).unwrap();
        data.degree_plans[0].name = "First".into();
        stale.degree_plans[0].name = "Other".into();
        let guard = LockedFolder::open(&dir, &folder).unwrap();
        assert!(first.push(&dir, &data).is_err());
        drop(guard);
        first.push(&dir, &data).unwrap();
        set_mtime(&file, time);
        let winner = fs::read(&file).unwrap();
        assert!(second.push(&other, &stale).is_err());
        assert!(second.push(&other, &stale).is_err());
        assert_eq!(fs::read(&file).unwrap(), winner);
        save_user(&other, &stale).unwrap();
        set_mtime(&other.join("user.json"), time + Duration::from_secs(1));
        let mut restarted = FolderSync::default();
        let stamp = read_stamp(&other);
        assert!(restarted.pull(&other, &stale, &stamp).unwrap().is_none());
        assert!(restarted.push(&other, &stale).is_err());
        assert_eq!(fs::read(&file).unwrap(), winner);
        fs::remove_file(&file).unwrap();
        assert!(first.push(&dir, &data).is_err());
        assert!(!file.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn relaunch_after_local_writes_can_push_to_the_unchanged_folder() {
        let dir = temp_dir("offline");
        let folder = dir.join("shared");
        let path = Some(folder.display().to_string());
        let (mut sync, mut data) =
            FolderSync::configure(&dir, &UserData::default(), true, path).unwrap();
        data.watchlist.push(
            serde_json::from_value(serde_json::json!({
                "termCode": "202710", "crn": "12345",
                "courseKey": {"subject": "CS", "number": "3000"}
            }))
            .unwrap(),
        );
        let (data, stamp) = save_merging(&dir, &data, &FileStamp::empty()).unwrap();
        sync.push(&dir, &data).unwrap();

        // A seat-watch pass and an MCP edit both save locally while the UI is closed.
        let mut checked = data;
        checked.watchlist[0].last_checked_at = Some(123.0);
        save_merging(&dir, &checked, &stamp).unwrap();
        crate::planfile::create_plan(&dir, "Offline", vec![]).unwrap();
        set_mtime(&folder.join("user.json"), SystemTime::UNIX_EPOCH);
        let (mut local, stamp) = load_stamped(&dir);
        let mut restarted = FolderSync::default();
        assert!(restarted.pull(&dir, &local, &stamp).unwrap().is_none());
        assert!(!restarted.needs_reconnect(&local));
        local.add_degree_plan(degree("Next save"));
        let (saved, _) = save_merging(&dir, &local, &stamp).unwrap();
        restarted.push(&dir, &saved).unwrap();
        let shared = load_user_checked(&folder).unwrap();
        assert_eq!(names(&shared), ["Offline", "Next save"]);
        assert_eq!(shared.watchlist[0].last_checked_at, Some(123.0));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn relaunch_after_conflict_preserves_local_edits_across_newer_folder_saves() {
        let dir = temp_dir("conflict");
        let folder = dir.join("shared");
        let other = dir.join("other");
        let path = Some(folder.display().to_string());
        let connect = |dir: &Path| {
            let (mut sync, data) =
                FolderSync::configure(dir, &UserData::default(), true, path.clone()).unwrap();
            let (data, stamp) = save_merging(dir, &data, &FileStamp::empty()).unwrap();
            sync.push(dir, &data).unwrap();
            (sync, data, stamp)
        };
        let (mut a, mut local, stamp) = connect(&dir);
        let (mut b, mut remote, other_stamp) = connect(&other);
        remote.add_degree_plan(degree("B first"));
        let (mut remote, other_stamp) = save_merging(&other, &remote, &other_stamp).unwrap();
        b.push(&other, &remote).unwrap();
        local.add_degree_plan(degree("A only edit"));
        let (local, _) = save_merging(&dir, &local, &stamp).unwrap();
        assert!(a.push(&dir, &local).is_err());
        remote.add_degree_plan(degree("B second"));
        let (remote, _) = save_merging(&other, &remote, &other_stamp).unwrap();
        b.push(&other, &remote).unwrap();
        let file = folder.join("user.json");
        let winner = fs::read(&file).unwrap();
        for _ in 0..2 {
            let (mut local, stamp) = load_stamped(&dir);
            set_mtime(&file, stamp.mtime.unwrap() + Duration::from_secs(10));
            let mut restarted = FolderSync::default();
            assert!(restarted.pull(&dir, &local, &stamp).unwrap().is_none());
            assert!(restarted.needs_reconnect(&local));
            assert_eq!(names(&local), ["A only edit"]);
            local.preferences.show_weekends = !local.preferences.show_weekends;
            let (saved, _) = save_merging(&dir, &local, &stamp).unwrap();
            assert!(restarted.push(&dir, &saved).is_err());
            assert_eq!(fs::read(&file).unwrap(), winner);
        }
        let (local, stamp) = load_stamped(&dir);
        let (mut sync, combined) = FolderSync::configure(&dir, &local, true, path).unwrap();
        let (saved, _) = save_merging(&dir, &combined, &stamp).unwrap();
        sync.push(&dir, &saved).unwrap();
        assert_eq!(
            names(&load_user(&folder)),
            ["B first", "B second", "A only edit"]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn relaunch_does_not_follow_a_replaced_folder_or_undo_a_deletion() {
        let dir = temp_dir("replaced-folder");
        let folder = dir.join("shared");
        let path = Some(folder.display().to_string());
        let (mut sync, data) =
            FolderSync::configure(&dir, &UserData::default(), true, path).unwrap();
        let (data, stamp) = save_merging(&dir, &data, &FileStamp::empty()).unwrap();
        sync.push(&dir, &data).unwrap();
        let file = folder.join("user.json");
        let bytes = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        let mut restarted = FolderSync::default();
        assert!(restarted.pull(&dir, &data, &stamp).unwrap().is_none());
        assert!(restarted.push(&dir, &data).is_err());
        assert!(!file.exists());

        fs::rename(&folder, dir.join("old")).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(&file, &bytes).unwrap();
        assert!(restarted.pull(&dir, &data, &stamp).unwrap().is_none());
        assert!(restarted.push(&dir, &data).is_err());
        assert_eq!(fs::read(&file).unwrap(), bytes);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folder_cannot_replace_local_file_through_a_directory_alias() {
        let dir = temp_dir("sync-alias");
        let mut sync = FolderSync::default();
        let alias = dir.join("alias");
        std::os::unix::fs::symlink(&dir, &alias).unwrap();
        let mut data = UserData::default();
        data.add_degree_plan(student_plan("Plan", Some(("LOCAL", "LOCAL_ID"))));
        data.preferences.folder_sync_enabled = true;
        save_user(&dir, &data).unwrap();
        let before = fs::read(dir.join("user.json")).unwrap();
        for path in [&dir, &alias] {
            data.preferences.folder_sync_path = Some(path.display().to_string());
            for enabled in [false, true] {
                let result = FolderSync::configure(
                    &dir,
                    &UserData::default(),
                    enabled,
                    data.preferences.folder_sync_path.clone(),
                );
                assert!(result.is_err());
            }
            assert!(sync.pull(&dir, &data, &FileStamp::empty()).is_err());
            assert!(sync.push(&dir, &data).unwrap_err().contains("separate"));
            assert_eq!(fs::read(dir.join("user.json")).unwrap(), before);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn newer_folder_restores_only_matching_local_fields_and_preferences() {
        let dir = temp_dir("sync-in");
        let mut sync = FolderSync::default();
        let folder = dir.join("shared");
        fs::create_dir(&folder).unwrap();
        let mut local = UserData::default();
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        local.preferences.seat_check_minutes = 30;
        local.search_history.push("local query".into());
        local.add_degree_plan(student_plan("Original", Some(("LOCAL", "unused"))));
        local.degree_plans[0].student_id = None;
        local.degree_plans[0].imported_from = Some("LOCAL.pdf".into());
        save_user(&dir, &local).unwrap();
        let stamp = read_stamp(&dir);
        assert!(sync.pull(&dir, &stamp.baseline, &stamp).unwrap().is_none());
        sync.push(&dir, &stamp.baseline).unwrap();
        let mut remote = UserData::default();
        remote.preferences.include_student_in_export = true;
        remote.preferences.show_weekends = true;
        let mut plan = student_plan("Changed", Some(("REMOTE", "REMOTE_ID")));
        plan.id = local.degree_plans[0].id;
        remote.degree_plans = vec![student_plan("New", Some(("OTHER", "OTHER_ID"))), plan];
        for plan in &mut remote.degree_plans {
            plan.imported_from = Some("REMOTE_ID.pdf".into());
        }
        let path = folder.join("user.json");
        fs::write(&path, export_json(&remote, true)).unwrap();
        let time = stamp.mtime.unwrap();
        set_mtime(&path, time);
        assert!(sync.pull(&dir, &local, &stamp).unwrap().is_none());
        set_mtime(&path, time + Duration::from_secs(10));
        let incoming = sync.pull(&dir, &local, &stamp).unwrap().unwrap();
        // A failed or interrupted save must offer the same pull again.
        let mut restarted = FolderSync::default();
        assert_eq!(
            restarted.pull(&dir, &local, &stamp).unwrap().as_ref(),
            Some(&incoming)
        );
        let (saved, next) = save_merging(&dir, &incoming, &stamp).unwrap();
        restarted.record_pull(&dir, incoming, &next).unwrap();
        assert_eq!(saved, load_user_checked(&dir).unwrap());
        assert_eq!(names(&saved), ["New", "Changed"]);
        assert_eq!(saved.degree_plans[0].student_name, None);
        assert_eq!(saved.degree_plans[0].student_id, None);
        assert_eq!(saved.degree_plans[0].imported_from, None);
        assert_eq!(
            saved.degree_plans[1].imported_from.as_deref(),
            Some("LOCAL.pdf")
        );
        assert_eq!(saved.degree_plans[1].student_name.as_deref(), Some("LOCAL"));
        assert_eq!(saved.degree_plans[1].student_id, None);
        assert_eq!(saved.search_history, local.search_history);
        local.preferences.show_weekends = true;
        assert_eq!(saved.preferences, local.preferences);

        let mut edited = saved;
        edited.add_degree_plan(degree("Offline"));
        let (edited, next) = save_merging(&dir, &edited, &next).unwrap();
        let mut restarted = FolderSync::default();
        assert!(restarted.pull(&dir, &edited, &next).unwrap().is_none());
        restarted.push(&dir, &edited).unwrap();
        assert_eq!(names(&load_user(&folder)), ["New", "Changed", "Offline"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_replaced_collection_is_required_before_import() {
        let mut local = UserData::default();
        local.add_degree_plan(degree("Keep"));
        local.create_plan("Keep schedule", "202710");
        let key = crate::model::CourseKey::parse("CS 3000").unwrap();
        local.saved.push(crate::model::SavedCourse {
            term_code: "202710".into(),
            key: key.clone(),
            saved_at: 1.0,
        });
        local.watchlist.push(
            serde_json::from_value(serde_json::json!({
                "termCode": "202710", "crn": "12345", "courseKey": key
            }))
            .unwrap(),
        );
        local.recents.push(crate::model::RecentCourse {
            term_code: "202710".into(),
            key,
            viewed_at: 1.0,
        });
        local.dismissed_equivalences.push("keep".into());
        local.search_history.push("local".into());
        for key in [
            "plans",
            "saved",
            "watchlist",
            "degreePlans",
            "recents",
            "dismissedEquivalences",
            "searchHistory",
        ] {
            let mut snapshot = serde_json::to_value(UserData::default()).unwrap();
            snapshot.as_object_mut().unwrap().remove(key);
            let text = snapshot.to_string();
            assert!(import_snapshot(&text).is_err(), "{key}");
            if key == "searchHistory" {
                let pulled = folder_snapshot(&text, &local).unwrap();
                assert_eq!(pulled.search_history, local.search_history);
            } else {
                assert!(folder_snapshot(&text, &local).is_err(), "{key}");
                assert_eq!(import_folder_json(&text, &local), local);
            }
        }
    }

    /// What the previous merge wrote: the forked plan reused every row ID.
    fn legacy_fork(credits: [f64; 2], linked: [f64; 2]) -> UserData {
        use crate::model::{
            CourseKey, DegreePlanCourse, DegreePlanTerm, PlanSeason, RequirementSubstitution,
            SubstitutionChange,
        };

        let key = CourseKey::parse("CS 8982").unwrap();
        let done = DegreePlanCourse::catalog(key.clone(), "Earlier", 1.0);
        let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
        term.courses.push(DegreePlanCourse::catalog(
            key.clone(),
            "Readings",
            credits[0],
        ));
        let mut plan = degree("Plan");
        plan.substitutions.push(RequirementSubstitution {
            id: uuid::Uuid::new_v4(),
            rule_id: "elective".into(),
            rule_title: "Elective".into(),
            change: SubstitutionChange::count_row(key.clone(), done.id),
            note: String::new(),
            approved_on: None,
            created_at: None,
        });
        plan.completed.push(done);
        plan.terms.push(term);
        let mut data = UserData::default();
        data.add_degree_plan(plan);
        let mut fork = data.degree_plans[0].clone();
        fork.id = uuid::Uuid::new_v4();
        fork.name = format!("Plan{}", crate::merge::EDITED_IN_APP);
        fork.is_primary = false;
        fork.terms[0].courses[0].credits = credits[1];
        data.degree_plans.push(fork);
        for (name, credits) in ["Fall", "Fall copy"].into_iter().zip(linked) {
            let id = data.create_plan(name, "202710").id;
            data.add_course(key.clone(), id);
            let row = &mut data.plans.last_mut().unwrap().courses[0];
            row.degree_row_id = Some(data.degree_plans[0].terms[0].courses[0].id);
            row.credits = Some(credits);
        }
        data.plan_revisions = data
            .degree_plans
            .iter()
            .map(|plan| (plan.id.to_string(), 3))
            .collect();
        data
    }

    #[test]
    fn legacy_conflict_copies_load_with_separate_rows_and_accept_unrelated_saves() {
        use crate::model::SubstitutionChange;
        use crate::planlogic::{set_chosen_credits, CreditEdit};

        let dir = temp_dir("legacy-fork");
        let old = legacy_fork([5.0, 3.0], [5.0, 3.0]);
        let text = serde_json::to_string_pretty(&old).unwrap();
        assert!(import_snapshot(&text).unwrap_err().contains("duplicate"));
        assert!(folder_snapshot(&text, &UserData::default()).is_err());
        fs::write(dir.join("user.json"), &text).unwrap();

        let (mut data, stamp) = load_stamped(&dir);
        assert_eq!(load_user_checked(&dir).unwrap(), data);
        assert_eq!(fs::read_to_string(dir.join("user.json")).unwrap(), text);
        assert_eq!(names(&data), names(&old));
        assert_eq!(data.degree_plans[0], old.degree_plans[0]);
        let ids: Vec<_> = (data.degree_plans.iter())
            .map(|plan| (plan.completed[0].id, plan.terms[0].courses[0].id))
            .collect();
        assert!(ids[0].0 != ids[1].0 && ids[0].1 != ids[1].1);
        for (index, (done, planned)) in ids.iter().enumerate() {
            let SubstitutionChange::CountCourse(counted) =
                &data.degree_plans[index].substitutions[0].change
            else {
                panic!("missing row substitution");
            };
            assert_eq!(counted.row, Some(*done));
            // The credits say which copy each schedule followed.
            assert_eq!(data.plans[index].courses[0].degree_row_id, Some(*planned));
            assert!(data.plans[index].courses[0].degree_row_choices.is_empty());
        }

        data.preferences.show_weekends = true;
        let (saved, _) = save_merging(&dir, &data, &stamp).unwrap();
        assert_eq!(saved.plan_revisions, old.plan_revisions);
        let (mut reopened, stamp) = load_stamped(&dir);
        assert_eq!(reopened, saved);
        import_snapshot(&fs::read_to_string(dir.join("user.json")).unwrap()).unwrap();

        set_chosen_credits(&mut reopened, CreditEdit::DegreeRow(ids[1].1), 7.0);
        save_merging(&dir, &reopened, &stamp).unwrap();
        let edited = load_user_checked(&dir).unwrap();
        for (index, credits) in [5.0, 7.0].into_iter().enumerate() {
            let degree = &edited.degree_plans[index].terms[0].courses[0];
            assert_eq!(degree.credits, credits);
            assert_eq!(edited.plans[index].courses[0].credits, Some(credits));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_ambiguous_legacy_link_waits_for_the_user_to_choose_a_plan() {
        use crate::planlogic::{choose_degree_link, degree_link_choices};

        let dir = temp_dir("legacy-choice");
        let old = legacy_fork([4.0, 4.0], [4.0, 4.0]);
        let schedule = old.plans[0].id;
        fs::write(
            dir.join("user.json"),
            serde_json::to_string_pretty(&old).unwrap(),
        )
        .unwrap();
        // A plan tool can be the first writer without losing the choice.
        let id = old.degree_plans[1].id;
        crate::planfile::update_plan(&dir, id, 3, |plan| {
            plan.name = "Renamed".into();
            Ok(())
        })
        .unwrap();
        let (data, stamp) = load_stamped(&dir);
        assert_eq!(data.plans[0].courses[0].degree_row_id, None);
        let plans = [
            (old.degree_plans[0].id, "Plan".to_string()),
            (id, "Renamed".to_string()),
        ];
        assert_eq!(degree_link_choices(&data, schedule), plans);
        import_snapshot(&export_json(&data, false)).unwrap();

        for choice in [None, Some(plans[0].0), Some(id)] {
            let mut chosen = data.clone();
            choose_degree_link(&mut chosen, schedule, choice);
            assert!(degree_link_choices(&chosen, schedule).is_empty());
            assert_eq!(degree_link_choices(&chosen, old.plans[1].id), plans);
            let expected = choice.map(|id| {
                let plan = chosen.degree_plans.iter().find(|plan| plan.id == id);
                plan.unwrap().terms[0].courses[0].id
            });
            assert_eq!(chosen.plans[0].courses[0].degree_row_id, expected);
            if choice == Some(id) {
                save_merging(&dir, &chosen, &stamp).unwrap();
                assert_eq!(load_user_checked(&dir).unwrap().plans, chosen.plans);
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn linking_one_plan_keeps_the_choices_of_an_unrelated_group() {
        use crate::planlogic::{choose_degree_link, degree_link_choices, degree_link_labels};

        // Two unrelated pairs of copied plans, both undecided on one schedule.
        let dir = temp_dir("legacy-groups");
        let mut old = legacy_fork([4.0, 4.0], [4.0, 4.0]);
        let mut second = legacy_fork([3.0, 3.0], [3.0, 3.0]);
        for plan in &mut second.degree_plans {
            plan.is_primary = false;
        }
        old.degree_plans.append(&mut second.degree_plans);
        let row = second.plans[0].courses[0].clone();
        old.plans[0].courses.push(row);
        fs::write(
            dir.join("user.json"),
            serde_json::to_string_pretty(&old).unwrap(),
        )
        .unwrap();
        let data = load_user_checked(&dir).unwrap();
        let schedule = data.plans[0].id;
        let ids: Vec<_> = data.degree_plans.iter().map(|plan| plan.id).collect();
        let planned = |index: usize| data.degree_plans[index].terms[0].courses[0].id;
        let offered = |data: &UserData| -> Vec<_> {
            let choices = degree_link_choices(data, schedule);
            choices.into_iter().map(|(id, _)| id).collect()
        };
        assert_eq!(offered(&data), ids);

        let mut chosen = data.clone();
        choose_degree_link(&mut chosen, schedule, Some(ids[1]));
        let rows = &chosen.plans[0].courses;
        assert_eq!(rows[0].degree_row_id, Some(planned(1)));
        assert!(rows[0].degree_row_choices.is_empty());
        assert_eq!(rows[1], data.plans[0].courses[1]);
        assert_eq!(rows[1].degree_row_choices, [planned(2), planned(3)]);
        assert_eq!(offered(&chosen), ids[2..]);
        choose_degree_link(&mut chosen, schedule, Some(ids[2]));
        let linked: Vec<_> = (chosen.plans[0].courses.iter())
            .map(|row| row.degree_row_id)
            .collect();
        assert_eq!(linked, [Some(planned(1)), Some(planned(2))]);
        assert!(offered(&chosen).is_empty());

        let mut separate = data.clone();
        choose_degree_link(&mut separate, schedule, None);
        assert!(offered(&separate).is_empty());
        for row in &separate.plans[0].courses {
            assert_eq!(row.degree_row_id, None);
            assert!(row.degree_row_choices.is_empty());
        }

        // Only plans that share a name need their position.
        let mut named = data.clone();
        for (plan, name) in named
            .degree_plans
            .iter_mut()
            .zip(["A", "B", "Same", "Same "])
        {
            plan.name = name.into();
        }
        let labels: Vec<_> = (degree_link_labels(&named, schedule).into_iter())
            .map(|(_, label)| label)
            .collect();
        assert_eq!(labels[..2], ["A", "B"]);
        assert_eq!(labels[2], "Same (number 3 in Degree Plans)");
        assert_eq!(labels[3], "Same (number 4 in Degree Plans)");
        // A choice whose other copy was deleted is still offered, by name alone.
        named.degree_plans.truncate(3);
        choose_degree_link(&mut named, schedule, Some(ids[0]));
        assert_eq!(
            degree_link_labels(&named, schedule),
            [(ids[2], "Same".to_string())]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn local_files_with_repeated_or_empty_ids_stay_editable() {
        let dir = temp_dir("legacy-ids");
        let mut old = legacy_fork([4.0, 4.0], [4.0, 4.0]);
        old.plans.clear();
        let plan = &mut old.degree_plans[0];
        plan.terms.push(plan.terms[0].clone());
        plan.terms[1].year = 2027;
        plan.completed[0].id = uuid::Uuid::nil();
        fs::write(
            dir.join("user.json"),
            serde_json::to_string_pretty(&old).unwrap(),
        )
        .unwrap();
        let (mut data, stamp) = load_stamped(&dir);
        assert_eq!(load_user_checked(&dir).unwrap(), data);
        let plan = &data.degree_plans[0];
        assert_ne!(plan.terms[0].id, plan.terms[1].id);
        assert!(!plan.completed[0].id.is_nil());
        data.search_history.push("saved".into());
        save_merging(&dir, &data, &stamp).unwrap();
        assert_eq!(load_user_checked(&dir).unwrap(), data);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn neither_native_nor_flatpak_storage_can_be_the_sync_folder() {
        let home = temp_dir("storage-alias");
        TEST_HOME.set(Some(home.clone()));
        let native = native_data_dir(Some(&home), None);
        let flatpak = flatpak_data_dir(&home);
        let alias = home.join("alias");
        for (local_dir, other) in [(&native, &flatpak), (&flatpak, &native)] {
            for populated in [false, true] {
                let _ = fs::remove_dir_all(&native);
                let _ = fs::remove_dir_all(&flatpak);
                let _ = fs::remove_file(&alias);
                let mut data = UserData::default();
                data.add_degree_plan(student_plan("Mine", Some(("NAME_MARKER", "ID_MARKER"))));
                data.preferences.folder_sync_enabled = true;
                save_user(local_dir, &data).unwrap();
                let time = file_mtime(&local_dir.join("user.json")).unwrap();
                if populated {
                    save_user(other, &UserData::default()).unwrap();
                    set_mtime(&other.join("user.json"), time + Duration::from_secs(10));
                }
                let read = |dir: &Path| fs::read(dir.join("user.json")).ok();
                let before = (read(local_dir), read(other));
                fs::create_dir_all(other).unwrap();
                std::os::unix::fs::symlink(other, &alias).unwrap();
                for path in [other, &alias] {
                    data.preferences.folder_sync_path = Some(path.display().to_string());
                    for enabled in [false, true] {
                        let error = FolderSync::configure(
                            local_dir,
                            &UserData::default(),
                            enabled,
                            data.preferences.folder_sync_path.clone(),
                        )
                        .unwrap_err();
                        assert!(error.contains("separate"), "{error}");
                    }
                    let mut sync = FolderSync::default();
                    let stamp = read_stamp(local_dir);
                    assert!(sync.pull(local_dir, &data, &stamp).is_err());
                    assert!(sync
                        .push(local_dir, &data)
                        .unwrap_err()
                        .contains("separate"));
                    assert_eq!((read(local_dir), read(other)), before);
                }
            }
        }
        TEST_HOME.set(None);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn rejecting_the_active_directory_creates_no_missing_parents() {
        let root = temp_dir("missing-active");
        let active = root.join("missing/parent/local");
        let error = FolderSync::configure(
            &active,
            &UserData::default(),
            true,
            Some(active.display().to_string()),
        )
        .unwrap_err();
        assert_eq!(error, SEPARATE_FOLDER_REQUIRED);
        assert!(!active.exists());
        assert!(!root.join("missing").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejecting_missing_local_storage_does_not_create_it() {
        let root = temp_dir("storage-missing");
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&home, &alias).unwrap();
        TEST_HOME.set(Some(home.clone()));
        let native = native_data_dir(Some(&home), None);
        let flatpak = flatpak_data_dir(&home);
        for (local_dir, other, top) in [(&native, &flatpak, ".var"), (&flatpak, &native, ".local")]
        {
            let below_home = other.strip_prefix(&home).unwrap();
            for path in [
                other.clone(),
                alias.join(below_home),
                home.join("missing/..").join(below_home),
            ] {
                let mut data = UserData::default();
                data.preferences.folder_sync_enabled = true;
                data.preferences.folder_sync_path = Some(path.display().to_string());
                for enabled in [false, true] {
                    let error = FolderSync::configure(
                        local_dir,
                        &UserData::default(),
                        enabled,
                        data.preferences.folder_sync_path.clone(),
                    )
                    .unwrap_err();
                    assert_eq!(error, SEPARATE_FOLDER_REQUIRED);
                }
                let mut sync = FolderSync::default();
                let stamp = FileStamp::empty();
                assert!(sync.pull(local_dir, &data, &stamp).is_err());
                assert!(sync.push(local_dir, &data).is_err());
                assert!(!home.join(top).exists(), "{}", path.display());
                assert!(!home.join("missing").exists());
            }
            // A separate folder that does not exist yet is still created.
            let shared = home.join("sync/shared");
            FolderSync::configure(
                local_dir,
                &UserData::default(),
                true,
                Some(shared.display().to_string()),
            )
            .unwrap();
            assert!(shared.is_dir());
            fs::remove_dir_all(&home).unwrap();
            fs::create_dir(&home).unwrap();
        }
        TEST_HOME.set(None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exports_clear_the_sync_folder_and_keep_local_settings() {
        let mut data = UserData::default();
        data.add_degree_plan(student_plan("Plan", Some(("NAME_MARKER", "ID_MARKER"))));
        data.degree_plans[0].imported_from = Some("PDF_MARKER.pdf".into());
        data.preferences.folder_sync_path = Some("/home/PATH_NAME/StudentID_PATH_ID".into());
        for enabled in [false, true] {
            data.preferences.folder_sync_enabled = enabled;
            let original = data.clone();
            for include in [false, true] {
                let text = export_json(&data, include);
                for marker in ["PATH_NAME", "PATH_ID", "folderSyncPath"] {
                    assert!(!text.contains(marker), "{marker}");
                }
                for marker in ["NAME_MARKER", "ID_MARKER", "PDF_MARKER"] {
                    assert_eq!(text.contains(marker), include, "{marker}");
                }
                let shared = import_snapshot(&text).unwrap().preferences;
                assert!(!shared.folder_sync_enabled);
                assert_eq!(data, original);
            }
        }
    }

    #[test]
    fn exports_are_private_and_a_failed_write_keeps_the_previous_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("private-export");
        let path = dir.join("plan.pdf");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        write_private_export(&path, b"first").unwrap();
        assert_eq!(
            (mode(&path), fs::read(&path).unwrap()),
            (0o600, b"first".into())
        );

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        FAIL_PRIMARY_STAGE.set(true);
        assert!(write_private_export(&path, b"partial").is_err());
        assert_eq!(
            (mode(&path), fs::read(&path).unwrap()),
            (0o644, b"first".into())
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        let link = dir.join("link.pdf");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        write_private_export(&link, b"second").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(
            (mode(&path), fs::read(&path).unwrap()),
            (0o600, b"second".into())
        );
        assert!(write_private_export(&dir, b"directory").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_legacy_local_files_can_omit_nested_export_fields() {
        let dir = temp_dir("legacy-plan");
        let mut local = UserData::default();
        local.add_degree_plan(degree("Keep"));
        let schedule = local.create_plan("Schedule", "202710");
        local.add_course(
            crate::model::CourseKey::parse("CS 3000").unwrap(),
            schedule.id,
        );
        local.plans[0].preferences = Some(Default::default());
        let complete = serde_json::to_value(&local).unwrap();
        assert_eq!(import_snapshot(&complete.to_string()).unwrap(), local);
        for path in [
            "/degreePlans/0",
            "/plans/0",
            "/plans/0/filters",
            "/plans/0/preferences",
            "/plans/0/courses/0",
            "/preferences",
        ] {
            for key in complete.pointer(path).unwrap().as_object().unwrap().keys() {
                let mut partial = complete.clone();
                partial
                    .pointer_mut(path)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .remove(key);
                let text = partial.to_string();
                if path == "/plans/0" && key == "preferences" {
                    // Schedule preferences are optional as a whole.
                    assert!(import_snapshot(&text).is_ok());
                    assert!(folder_snapshot(&text, &local).is_ok());
                    continue;
                }
                assert!(import_snapshot(&text).is_err(), "{path}/{key}");
                assert!(folder_snapshot(&text, &local).is_err(), "{path}/{key}");
            }
        }
        let legacy = serde_json::json!({"degreePlans": [{"id": local.degree_plans[0].id}]});
        fs::write(dir.join("user.json"), legacy.to_string()).unwrap();
        let decoded = load_user_checked(&dir).unwrap();
        assert_eq!(decoded.degree_plans[0].id, local.degree_plans[0].id);
        assert!(decoded.degree_plans[0].terms.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replacements_reject_ambiguous_row_ids_before_merging() {
        use crate::model::{CourseKey, DegreePlanCourse, DegreePlanTerm, PlanSeason};

        let dir = temp_dir("duplicate-rows");
        let folder = dir.join("shared");
        fs::create_dir(&folder).unwrap();
        let path = Some(folder.display().to_string());
        let mut local = UserData::default();
        let mut plan = degree("First");
        plan.completed
            .push(DegreePlanCourse::other("Done", "", 4.0));
        let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
        term.courses.push(DegreePlanCourse::other("Next", "", 3.0));
        plan.terms.push(term);
        local.add_degree_plan(plan);
        let mut second = degree("Second");
        second
            .completed
            .push(DegreePlanCourse::other("Other", "", 2.0));
        local.add_degree_plan(second);
        let id = local.create_plan("Week", "202710").id;
        local.add_course(CourseKey::parse("CS 3000").unwrap(), id);
        local.add_course(CourseKey::parse("CS 8982").unwrap(), id);
        let valid = serde_json::to_value(&local).unwrap();
        assert!(import_snapshot(&valid.to_string()).is_ok());

        for (target, source) in [
            (
                "/degreePlans/0/terms/0/courses/0/id",
                "/degreePlans/0/completed/0/id",
            ),
            (
                "/degreePlans/1/completed/0/id",
                "/degreePlans/0/terms/0/courses/0/id",
            ),
            ("/plans/0/courses/1/id", "/plans/0/courses/0/id"),
        ] {
            for bad in [
                valid.pointer(source).unwrap().clone(),
                uuid::Uuid::nil().to_string().into(),
            ] {
                let mut input = valid.clone();
                *input.pointer_mut(target).unwrap() = bad;
                let text = input.to_string();
                assert!(import_snapshot(&text).is_err(), "{target}");
                assert!(folder_snapshot(&text, &local).is_err(), "{target}");
                fs::write(folder.join("user.json"), &text).unwrap();
                assert!(FolderSync::configure(&dir, &local, true, path.clone()).is_err());
                assert_eq!(fs::read_to_string(folder.join("user.json")).unwrap(), text);
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_folder_files_cannot_clear_local_data_or_be_overwritten() {
        let dir = temp_dir("sync-invalid");
        let mut sync = FolderSync::default();
        let folder = dir.join("shared");
        fs::create_dir(&folder).unwrap();
        let mut data = UserData::default();
        data.preferences.folder_sync_enabled = true;
        data.preferences.folder_sync_path = Some(folder.display().to_string());
        data.add_degree_plan(degree("Keep"));
        data.create_plan("Keep schedule", "202710");
        save_user(&dir, &data).unwrap();
        let stamp = read_stamp(&dir);
        let path = folder.join("user.json");
        let mut invalid = serde_json::to_value(&data).unwrap();
        invalid["plans"] = serde_json::json!([false]);
        let mut future = serde_json::to_value(&data).unwrap();
        future["version"] = 99.into();
        let mut bad_snapshots = vec![invalid.to_string(), future.to_string()];
        let mut invalid_prefs = serde_json::to_value(&data).unwrap();
        invalid_prefs["preferences"] = serde_json::json!([]);
        bad_snapshots.push(invalid_prefs.to_string());
        for key in ["degreePlans", "plans"] {
            let valid = serde_json::to_value(&data).unwrap();
            for id in [
                serde_json::Value::Null,
                "bad".into(),
                uuid::Uuid::nil().to_string().into(),
            ] {
                let mut snapshot = valid.clone();
                snapshot[key][0]["id"] = id;
                bad_snapshots.push(snapshot.to_string());
            }
            let mut missing = valid.clone();
            missing[key][0].as_object_mut().unwrap().remove("id");
            bad_snapshots.push(missing.to_string());
            let mut duplicate = valid.clone();
            duplicate[key]
                .as_array_mut()
                .unwrap()
                .push(valid[key][0].clone());
            bad_snapshots.push(duplicate.to_string());
        }
        let mut empty_plan = serde_json::to_value(&data).unwrap();
        empty_plan["degreePlans"] = serde_json::json!([{}]);
        bad_snapshots.push(empty_plan.to_string());
        let mut invalid_list = serde_json::to_value(&data).unwrap();
        invalid_list["degreePlans"][0]["courseEquivalences"] = true.into();
        bad_snapshots.push(invalid_list.to_string());
        let invalid_json = ["", "{", "null", "[]", "{}", r#"{"unrelated":true}"#];
        for bad in invalid_json
            .into_iter()
            .chain(bad_snapshots.iter().map(String::as_str))
        {
            assert!(import_snapshot(bad).is_err());
            fs::write(&path, bad).unwrap();
            set_mtime(&path, stamp.mtime.unwrap() + Duration::from_secs(10));
            assert!(sync.pull(&dir, &data, &stamp).is_err());
            assert_eq!(import_folder_json(bad, &data), data);
            assert!(sync.push(&dir, &data).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
            assert_eq!(load_user_checked(&dir).unwrap(), stamp.baseline);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    fn set_mtime(path: &Path, time: SystemTime) {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn names(data: &UserData) -> Vec<String> {
        data.degree_plans
            .iter()
            .map(|plan| plan.name.clone())
            .collect()
    }

    #[test]
    fn revision_or_hash_marks_an_outside_edit_and_mtime_alone_does_not() {
        let mut stamp = FileStamp::empty();
        stamp.hash = "abc".to_string();
        stamp.mtime = Some(SystemTime::UNIX_EPOCH);
        stamp.baseline.plan_revisions.insert("plan".to_string(), 1);
        let same_rev = stamp.baseline.plan_revisions.clone();
        let later = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(30));
        assert!(
            !file_changed(&stamp, "abc", later, &same_rev),
            "a newer mtime with the same hash is the file the app loaded"
        );
        assert!(
            file_changed(&stamp, "def", stamp.mtime, &same_rev),
            "a different hash is an outside edit even when the mtime matches"
        );
        let mut bumped = same_rev.clone();
        bumped.insert("plan".to_string(), 2);
        assert!(
            file_changed(&stamp, "abc", stamp.mtime, &bumped),
            "a new planRevisions entry is an outside edit"
        );
    }

    #[test]
    fn a_plan_with_no_recorded_revision_is_revision_one() {
        let dir = temp_dir("rev1");
        let mut data = UserData::default();
        let id = data.add_degree_plan(degree("From the app"));
        data.plan_revisions.clear();
        data.plan_revisions.insert(id.to_string(), 0);
        assert_eq!(plan_revision(&data, id), 1);
        data.plan_revisions.clear();
        fs::write(dir.join("user.json"), serde_json::to_string(&data).unwrap()).unwrap();
        let loaded = load_user(&dir);
        assert!(!loaded.plan_revisions.contains_key(&id.to_string()));
        assert_eq!(plan_revision(&loaded, id), 1);

        let mut edited = loaded;
        edited
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == id)
            .unwrap()
            .name = "Edited once".into();
        save_user(&dir, &edited).unwrap();
        assert_eq!(plan_revision(&load_user(&dir), id), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn different_plans_merge_and_the_same_plan_is_copied() {
        let dir = temp_dir("plans");
        let mut app = UserData::default();
        let mine = app.add_degree_plan(degree("Mine"));
        let shared = app.add_degree_plan(degree("Shared"));
        let schedule = app.create_plan("Week", "202710").id;
        let (app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();
        let kept_revision = plan_revision(&app, mine);

        let mut mcp = load_user(&dir);
        mcp.add_degree_plan(degree("From MCP"));
        mcp.degree_plans
            .iter_mut()
            .find(|plan| plan.id == shared)
            .unwrap()
            .name = "Shared from MCP".to_string();
        mcp.create_plan("Other week", "202730");
        save_user(&dir, &mcp).unwrap();
        let disk_shared_revision = plan_revision(&load_user(&dir), shared);

        let mut editing = app.clone();
        editing
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == mine)
            .unwrap()
            .name = "Mine renamed".to_string();
        editing
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == shared)
            .unwrap()
            .name = "Shared from app".to_string();
        editing
            .plans
            .iter_mut()
            .find(|plan| plan.id == schedule)
            .unwrap()
            .name = "Week from app".to_string();
        let (saved, _) = save_merging(&dir, &editing, &stamp).unwrap();

        assert_eq!(
            saved
                .degree_plans
                .iter()
                .find(|plan| plan.id == mine)
                .unwrap()
                .name,
            "Mine renamed"
        );
        assert!(names(&saved).iter().any(|name| name == "From MCP"));
        assert_eq!(
            saved
                .degree_plans
                .iter()
                .find(|plan| plan.id == shared)
                .unwrap()
                .name,
            "Shared from MCP"
        );
        assert_eq!(plan_revision(&saved, shared), disk_shared_revision);
        assert!(saved.degree_plans.iter().any(|plan| {
            plan.name == "Shared from app (edited in app)" && plan.id != shared && !plan.is_primary
        }));
        assert_eq!(
            saved
                .plans
                .iter()
                .find(|plan| plan.id == schedule)
                .unwrap()
                .name,
            "Week from app"
        );
        assert!(saved.plans.iter().any(|plan| plan.name == "Other week"));
        assert_eq!(plan_revision(&saved, mine), kept_revision + 1);

        let text = fs::read_to_string(dir.join("user.json")).unwrap();
        let loaded = UserData::from_json_lossy(&text);
        assert_eq!(loaded.degree_plans.len(), saved.degree_plans.len());
        assert!(loaded
            .degree_plans
            .iter()
            .any(|plan| plan.name == "Shared from app (edited in app)"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn schedule_edited_on_both_sides_keeps_the_disk_copy() {
        let dir = temp_dir("schedule");
        let mut app = UserData::default();
        let schedule = app.create_plan("Week", "202710").id;
        let (app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();

        let mut mcp = load_user(&dir);
        mcp.plans
            .iter_mut()
            .find(|plan| plan.id == schedule)
            .unwrap()
            .name = "Week from MCP".to_string();
        save_user(&dir, &mcp).unwrap();

        let mut editing = app;
        editing
            .plans
            .iter_mut()
            .find(|plan| plan.id == schedule)
            .unwrap()
            .name = "Week from app".to_string();
        let (saved, _) = save_merging(&dir, &editing, &stamp).unwrap();
        assert_eq!(
            saved
                .plans
                .iter()
                .find(|plan| plan.id == schedule)
                .unwrap()
                .name,
            "Week from MCP"
        );
        assert!(saved.plans.iter().any(|plan| {
            plan.name == "Week from app (edited in app)" && plan.id != schedule && !plan.is_primary
        }));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn untouched_save_does_not_fork_and_an_outside_delete_is_kept() {
        let dir = temp_dir("delete");
        let mut app = UserData::default();
        let kept = app.add_degree_plan(degree("Kept"));
        let dropped = app.add_degree_plan(degree("Dropped"));
        let (mut app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();
        app.degree_plans
            .iter_mut()
            .find(|plan| plan.id == kept)
            .unwrap()
            .program = Some("CS".to_string());
        let (app, stamp) = save_merging(&dir, &app, &stamp).unwrap();
        assert_eq!(app.degree_plans.len(), 2);
        assert!(names(&app)
            .iter()
            .all(|name| !name.contains("edited in app")));

        let mut mcp = load_user(&dir);
        mcp.delete_degree_plan(dropped);
        save_user(&dir, &mcp).unwrap();

        let mut editing = app.clone();
        editing.preferences.preferred_campus = Some("Boston".to_string());
        let (saved, _) = save_merging(&dir, &editing, &stamp).unwrap();
        assert_eq!(
            saved.preferences.preferred_campus.as_deref(),
            Some("Boston")
        );
        assert!(saved.degree_plans.iter().all(|plan| plan.id != dropped));
        assert_eq!(
            saved
                .degree_plans
                .iter()
                .find(|plan| plan.id == kept)
                .unwrap()
                .name,
            "Kept"
        );
        assert!(names(&saved)
            .iter()
            .all(|name| !name.contains("edited in app")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_edit_of_a_deleted_plan_is_saved_as_a_copy() {
        let dir = temp_dir("deleted");
        let mut app = UserData::default();
        let plan = app.add_degree_plan(degree("Shared"));
        let (app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();

        let mut mcp = load_user(&dir);
        mcp.delete_degree_plan(plan);
        save_user(&dir, &mcp).unwrap();

        let mut editing = app;
        editing
            .degree_plans
            .iter_mut()
            .find(|item| item.id == plan)
            .unwrap()
            .name = "Still editing".to_string();
        let (saved, _) = save_merging(&dir, &editing, &stamp).unwrap();
        assert!(saved.degree_plans.iter().all(|item| item.id != plan));
        assert!(saved
            .degree_plans
            .iter()
            .any(|item| item.name == "Still editing (edited in app)"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_bytes_with_a_new_mtime_do_not_fork_a_copy() {
        let dir = temp_dir("mtime");
        let mut app = UserData::default();
        app.add_degree_plan(degree("Kept"));
        let (app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();
        let path = dir.join("user.json");
        set_mtime(
            &path,
            stamp.mtime.unwrap_or(SystemTime::UNIX_EPOCH) + Duration::from_secs(3600),
        );
        let (saved, _) = save_merging(&dir, &app, &stamp).unwrap();
        assert_eq!(saved.degree_plans.len(), 1);
        assert_eq!(saved.degree_plans[0].name, "Kept");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_change_at_the_same_mtime_still_merges() {
        let dir = temp_dir("hash");
        let mut app = UserData::default();
        let mine = app.add_degree_plan(degree("Mine"));
        let (app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();
        let mtime = stamp.mtime.expect("saved file has an mtime");

        let mut mcp = load_user(&dir);
        mcp.add_degree_plan(degree("From MCP"));
        save_user(&dir, &mcp).unwrap();
        set_mtime(&dir.join("user.json"), mtime);

        let mut editing = app;
        editing
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == mine)
            .unwrap()
            .name = "Mine renamed".to_string();
        let (saved, _) = save_merging(&dir, &editing, &stamp).unwrap();
        assert_eq!(
            saved
                .degree_plans
                .iter()
                .find(|plan| plan.id == mine)
                .unwrap()
                .name,
            "Mine renamed"
        );
        assert!(names(&saved).iter().any(|name| name == "From MCP"));
        assert!(names(&saved)
            .iter()
            .all(|name| !name.contains("edited in app")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_window_reloads_an_outside_write_and_merges_when_dirty() {
        let dir = temp_dir("reload");
        let mut app = UserData::default();
        let shared = app.add_degree_plan(degree("Shared"));
        let (app, stamp) = save_merging(&dir, &app, &FileStamp::empty()).unwrap();

        let mut mcp = load_user(&dir);
        mcp.add_degree_plan(degree("From MCP"));
        save_user(&dir, &mcp).unwrap();
        let (data, _) = fold_external(&dir, &app, &stamp)
            .unwrap()
            .expect("an outside plan should reload");
        assert!(names(&data).iter().any(|name| name == "From MCP"));

        let mut mcp = load_user(&dir);
        mcp.degree_plans
            .iter_mut()
            .find(|plan| plan.id == shared)
            .unwrap()
            .name = "Shared from MCP".to_string();
        save_user(&dir, &mcp).unwrap();
        let mut dirty = app;
        dirty
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == shared)
            .unwrap()
            .name = "Shared from app".to_string();
        let (data, _) = fold_external(&dir, &dirty, &stamp)
            .unwrap()
            .expect("a dirty window should merge the outside edit");
        assert_eq!(
            data.degree_plans
                .iter()
                .find(|plan| plan.id == shared)
                .unwrap()
                .name,
            "Shared from MCP"
        );
        assert!(data
            .degree_plans
            .iter()
            .any(|plan| plan.name == "Shared from app (edited in app)"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn aging_a_live_plan_lock_does_not_admit_a_second_writer() {
        use crate::planfile::{create_plan, update_plan, PlanFileError};

        let dir = temp_dir("aged-lock");
        let created = create_plan(&dir, "Original", vec![]).unwrap();
        let path = dir.join("user.json.lock");
        let inode = fs::metadata(&path).unwrap().ino();
        let saved = update_plan(&dir, created.plan.id, created.revision, |plan| {
            set_mtime(&path, SystemTime::UNIX_EPOCH);
            let error = UserLock::acquire_with_timeout(&dir, Duration::from_millis(25))
                .err()
                .expect("the active transaction must keep its lock");
            assert!(error.contains("Timed out"));
            assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
            plan.name = "Saved".into();
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        assert!(matches!(
            update_plan(&dir, created.plan.id, created.revision, |_| Ok(())),
            Err(PlanFileError::RevisionConflict { actual }) if actual == saved.revision
        ));
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        assert_eq!(names(&load_user_checked(&dir).unwrap()), ["Saved"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_replaces_both_files_without_modifying_existing_links() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("atomic");
        let path = dir.join("user.json");
        let backup = dir.join("user.json.bak");
        let mut data = UserData::default();
        save_user(&dir, &data).unwrap();
        assert!(!backup.exists());
        let first = fs::read(&path).unwrap();
        fs::hard_link(&path, dir.join("first")).unwrap();
        fs::hard_link(&path, dir.join("user.json.tmp")).unwrap();
        data.search_history.push("second".into());
        save_user(&dir, &data).unwrap();
        let second = fs::read(&path).unwrap();
        assert_ne!(first, second);
        fs::hard_link(&backup, dir.join("old-backup")).unwrap();
        data.search_history.clear();
        save_user(&dir, &data).unwrap();
        for name in ["first", "old-backup", "user.json.tmp"] {
            assert_eq!(fs::read(dir.join(name)).unwrap(), first);
        }
        assert_eq!(fs::read(&backup).unwrap(), second);
        for file in [path, backup] {
            assert_eq!(fs::metadata(file).unwrap().permissions().mode() & 0o077, 0);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn competing_writers_only_publish_complete_snapshots() {
        let dir = temp_dir("concurrent");
        let path = dir.join("user.json");
        let snapshots = ["A", "B"].map(|tag| {
            serde_json::to_vec(&serde_json::json!({"searchHistory": [tag.repeat(65536)]})).unwrap()
        });
        atomic_write(&dir, "user.json", &snapshots[0]).unwrap();
        let start = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            let dir = &dir;
            let start = &start;
            for bytes in &snapshots {
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..8 {
                        atomic_write(dir, "user.json", bytes).unwrap();
                    }
                });
            }
            start.wait();
            for _ in 0..128 {
                assert!(snapshots.contains(&fs::read(&path).unwrap()));
            }
        });
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn plan_tools_keep_published_changes_when_directory_sync_fails() {
        use crate::planfile::{create_plan, delete_plan, update_plan};

        let dir = temp_dir("plan-durability");
        save_user(&dir, &UserData::default()).unwrap();
        let initial = fs::read(dir.join("user.json")).unwrap();

        FAIL_PRIMARY_SYNC.set(true);
        let created = create_plan(&dir, "Only once", vec![]).unwrap();
        assert!(created.durability_warning.is_some());
        assert_eq!(created.revision, 1);
        assert_eq!(names(&load_user_checked(&dir).unwrap()), ["Only once"]);
        assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), initial);

        let id = created.plan.id;
        FAIL_PRIMARY_SYNC.set(true);
        let updated = update_plan(&dir, id, 1, |plan| {
            plan.name = "Updated".into();
            Ok(())
        })
        .unwrap();
        assert!(updated.durability_warning.is_some());
        assert_eq!(updated.revision, 2);
        assert_eq!(names(&load_user_checked(&dir).unwrap()), ["Updated"]);
        let before_delete = fs::read(dir.join("user.json")).unwrap();

        FAIL_PRIMARY_SYNC.set(true);
        assert!(delete_plan(&dir, id, 2).unwrap().is_some());
        assert!(load_user_checked(&dir).unwrap().degree_plans.is_empty());
        assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), before_delete);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_directory_sync_adopts_published_import_without_rotating_twice() {
        let dir = temp_dir("post-rename");
        let mut before = UserData::default();
        before.add_degree_plan(degree("Previous"));
        save_user(&dir, &before).unwrap();
        let old = fs::read(dir.join("user.json")).unwrap();
        let mut imported = UserData::default();
        imported.add_degree_plan(degree("Imported"));
        let stamp = read_stamp(&dir);

        FAIL_PRIMARY_SYNC.set(true);
        let (saved, next) = save_merging(&dir, &imported, &stamp).unwrap();
        assert!(next.durability_warning.is_some());
        assert_eq!(names(&saved), ["Imported"]);
        assert_eq!(saved, load_user_checked(&dir).unwrap());
        assert_eq!(next.baseline, saved);
        assert_eq!(next.hash, read_stamp(&dir).hash);
        assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), old);
        let (_, retried) = save_merging(&dir, &saved, &next).unwrap();
        assert!(retried.durability_warning.is_none());
        assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), old);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_primary_write_or_rename_preserves_the_original_pair() {
        let dir = temp_dir("failed-primary");
        let primary = dir.join("user.json");
        let backup = dir.join("user.json.bak");
        let mut data = UserData::default();
        data.add_degree_plan(degree("A"));
        save_user(&dir, &data).unwrap();
        let a = fs::read(&primary).unwrap();
        data.degree_plans[0].name = "B".into();
        save_user(&dir, &data).unwrap();
        let b = fs::read(&primary).unwrap();
        assert_ne!(a, b);
        let stamp = read_stamp(&dir);
        data.search_history.push("C".repeat(8192));

        for fail in [&FAIL_PRIMARY_STAGE, &FAIL_PRIMARY_RENAME] {
            fail.set(true);
            let error = save_merging(&dir, &data, &stamp).unwrap_err();
            assert!(error.contains("injected"), "{error}");
            assert_eq!(fs::read(&primary).unwrap(), b);
            assert_eq!(fs::read(&backup).unwrap(), a);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        }

        fs::remove_file(&backup).unwrap();
        FAIL_PRIMARY_RENAME.set(true);
        assert!(save_user(&dir, &data).is_err());
        assert_eq!(fs::read(&primary).unwrap(), b);
        assert!(!backup.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        save_user(&dir, &data).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backup_rotation_and_rollback_work_without_hard_links() {
        let dir = temp_dir("no-hard-links");
        let primary = dir.join("user.json");
        let backup = dir.join("user.json.bak");
        let mut data = UserData::default();
        save_user(&dir, &data).unwrap();
        let first = fs::read(&primary).unwrap();
        data.search_history.push("second".into());
        UNSUPPORTED_BACKUP_LINK.set(true);
        save_user(&dir, &data).unwrap();
        let second = fs::read(&primary).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), first);

        data.search_history.push("third".into());
        UNSUPPORTED_BACKUP_LINK.set(true);
        FAIL_PRIMARY_RENAME.set(true);
        let error = save_user(&dir, &data).unwrap_err();
        assert!(error.contains("injected primary rename failure"), "{error}");
        assert_eq!(fs::read(&primary).unwrap(), second);
        assert_eq!(fs::read(&backup).unwrap(), first);
        assert_eq!(fs::metadata(&backup).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);

        UNSUPPORTED_BACKUP_LINK.set(true);
        save_user(&dir, &data).unwrap();
        assert_eq!(load_user_checked(&dir).unwrap(), data);
        assert_eq!(fs::read(&backup).unwrap(), second);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_backup_rename_leaves_primary_intact_and_cleans_up() {
        let dir = temp_dir("blocked-backup");
        let legacy = br#"{"degreePlans":[]}"#;
        fs::write(dir.join("user.json"), legacy).unwrap();
        assert_eq!(load_user_checked(&dir).unwrap(), UserData::default());
        fs::create_dir(dir.join("user.json.bak")).unwrap();
        assert!(save_user(&dir, &UserData::default()).is_err());
        assert_eq!(fs::read(dir.join("user.json")).unwrap(), legacy);
        assert!(dir.join("user.json.lock").is_file());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_displays_backup_but_never_overwrites_an_invalid_primary() {
        let dir = temp_dir("recovery");
        let path = dir.join("user.json");
        let mut data = UserData::default();
        data.add_degree_plan(degree("Recovery"));
        save_user(&dir, &data).unwrap();
        let good = fs::read(&path).unwrap();
        save_user(&dir, &UserData::default()).unwrap();
        for bad in [
            b"{".as_slice(),
            b"\xff",
            b"null",
            b"[]",
            b"{}",
            br#"{"unrelated":true}"#,
            br#"{"version":1,"other":[]}"#,
            br#"{"version":"1"}"#,
            br#"{"version":99}"#,
            br#"{"degreePlans":[false]}"#,
            br#"{"plans":{}}"#,
        ] {
            fs::write(&path, bad).unwrap();
            let (stamp, warning) = load_with_warning(&dir);
            assert!(warning.is_some());
            assert_eq!(names(&stamp.baseline), ["Recovery"]);
            assert_eq!(load_user(&dir), stamp.baseline);
            assert!(load_user_checked(&dir).is_err());
            assert!(save_user(&dir, &data).is_err());
            assert!(save_merging(&dir, &data, &stamp).is_err());
            assert!(fold_external(&dir, &data, &stamp).unwrap().is_none());
            assert_eq!(fs::read(&path).unwrap(), bad);
            assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), good);
        }
        fs::remove_file(&path).unwrap();
        assert_eq!(load_user(&dir), UserData::default());
        assert!(load_with_warning(&dir).1.is_none());
        fs::write(&path, "{").unwrap();
        for bad in ["[]", "{}", r#"{"unrelated":true}"#] {
            fs::write(dir.join("user.json.bak"), bad).unwrap();
            let (stamp, warning) = load_with_warning(&dir);
            assert_eq!(stamp.baseline, UserData::default());
            assert!(warning.unwrap().contains("or its backup"));
            assert!(save_merging(&dir, &data, &stamp).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "{");
            assert_eq!(fs::read_to_string(dir.join("user.json.bak")).unwrap(), bad);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_file_is_left_in_place() {
        let dir = temp_dir("bad");
        fs::write(dir.join("user.json"), b"not json").unwrap();
        let stamp = read_stamp(&dir);
        let error = save_merging(&dir, &UserData::default(), &stamp).unwrap_err();
        assert!(error.contains("not valid JSON"));
        assert_eq!(fs::read(dir.join("user.json")).unwrap(), b"not json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_pull_decision_covers_each_branch() {
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let new = old + Duration::from_secs(60);
        // no folder file, or its time is unreadable
        assert!(!should_pull_folder(None, Some(old)));
        assert!(!should_pull_folder(None, None));
        // folder newer
        assert!(should_pull_folder(Some(new), Some(old)));
        // local newer
        assert!(!should_pull_folder(Some(old), Some(new)));
        // equal
        assert!(!should_pull_folder(Some(old), Some(old)));
        // local file missing or unreadable
        assert!(should_pull_folder(Some(old), None));
    }
}
