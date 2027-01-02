//! JSON user data under the XDG data directory, with one primary schedule and degree plan.
//!
//! Flatpak uses `~/.var/app/<application ID>/data/termorganize`
//! because that is `$XDG_DATA_HOME/termorganize` inside the sandbox. A native or AppImage
//! build uses `$XDG_DATA_HOME/termorganize` or `~/.local/share/termorganize`. When
//! `TERMORGANIZE_DATA` is unset, [`data_dir`] uses whichever of those already has
//! the newest accessible `user.json`, including the earlier Flatpak location.

use crate::index::CatalogIndex;
use crate::merge;
use crate::model::{DegreePlan, UserData, WatchItem};
use crate::planlogic;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const FLATPAK_APP_ID: &str = "io.github.alexmchadwick.term_organize_linux.TermOrganize";
pub const NATIVE_APP_ID: &str = "org.termorganize.TermOrganize";
const LOCK_WAIT: Duration = Duration::from_secs(5);
const STALE_LOCK: Duration = Duration::from_secs(30);

pub fn flatpak_data_dir(home: &Path) -> PathBuf {
    sandbox_data_dir(home, FLATPAK_APP_ID)
}

fn sandbox_data_dir(home: &Path, id: &str) -> PathBuf {
    home.join(".var/app").join(id).join("data/termorganize")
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
    // The first bundles used the native ID. Keep their data discoverable
    // from native and MCP installs without granting the sandbox home access.
    let legacy = sandbox_data_dir(home, NATIVE_APP_ID);
    [legacy, flatpak_data_dir(home), native]
        .into_iter()
        .max_by_key(|dir| user_file_mtime(dir))
        .expect("three candidate directories")
}

fn user_file_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir.join("user.json"))
        .and_then(|meta| meta.modified())
        .ok()
}

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("TERMORGANIZE_DATA") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    resolve_data_dir(home.as_deref(), xdg.as_deref())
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
}

impl FileStamp {
    pub fn empty() -> Self {
        Self {
            baseline: UserData::default(),
            hash: String::new(),
            mtime: None,
        }
    }
}

pub fn load_stamped(dir: &Path) -> (UserData, FileStamp) {
    let stamp = read_stamp(dir);
    (stamp.baseline.clone(), stamp)
}

pub fn read_stamp(dir: &Path) -> FileStamp {
    match inspect(dir) {
        Ok(disk) if disk.unreadable => FileStamp {
            baseline: UserData::default(),
            hash: disk.hash,
            mtime: disk.mtime,
        },
        Ok(disk) => FileStamp {
            baseline: disk.data.unwrap_or_default(),
            hash: disk.hash,
            mtime: disk.mtime,
        },
        Err(_) => FileStamp::empty(),
    }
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
    load_user_checked(dir).unwrap_or_else(|_| UserData::default())
}

/// Read `user.json` for a plan tool.
///
/// A missing file is an empty user. A file that exists but cannot be read,
/// is not JSON, or has a newer `version` than this build understands is an
/// error. Callers must not replace that file.
pub fn load_user_checked(dir: &Path) -> Result<UserData, String> {
    // Plan tools return these errors to MCP clients. Keep the local directory private.
    let text = match std::fs::read_to_string(dir.join("user.json")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UserData::default());
        }
        Err(error) => return Err(format!("user.json could not be read ({error})")),
    };
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("user.json is malformed JSON ({error})"))?;
    let Some(object) = value.as_object() else {
        return Err("user.json is malformed JSON (expected an object)".into());
    };
    if let Some(version) = object.get("version") {
        let Some(version) = version.as_i64() else {
            return Err("user.json is malformed JSON (version is not an integer)".into());
        };
        if version > i64::from(crate::model::USER_FILE_VERSION) {
            return Err(format!("user.json has unknown newer version {version}"));
        }
    }
    let mut data = UserData::from_json_lossy(&text);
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
    save_user_locked(dir, data)
}

pub(crate) fn save_user_locked(dir: &Path, data: &UserData) -> Result<(), String> {
    let previous = load_user_checked(dir)?;
    let mut data = data.clone();
    keep_one_primary(&mut data);
    bump_plan_revisions(&mut data, &previous);
    commit_user(dir, &data, None).map(|_| ())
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
    save_merging_locked(dir, local, stamp, None)
}

/// Like [`save_merging`], for a save that holds no new edits by the user. The
/// file's modified time becomes `time`, or stays as it is when that is later, so
/// the save does not make a folder copy from another computer look older.
fn save_merging_at(
    dir: &Path,
    local: &UserData,
    stamp: &FileStamp,
    time: Option<SystemTime>,
) -> Result<(UserData, FileStamp), String> {
    let _lock = UserLock::acquire(dir)?;
    save_merging_locked(dir, local, stamp, time)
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
            },
        )));
    }
    save_merging_locked(dir, memory, stamp, None).map(Some)
}

/// `time` is the earliest modified time to give the file. `None` uses the current time.
fn save_merging_locked(
    dir: &Path,
    local: &UserData,
    stamp: &FileStamp,
    time: Option<SystemTime>,
) -> Result<(UserData, FileStamp), String> {
    let mut last_error = String::from("could not read user.json");
    for _ in 0..3 {
        let disk = match inspect(dir) {
            Ok(disk) => disk,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        if disk.unreadable {
            return Err(
                "user.json on disk is not valid JSON, so it was left unchanged".to_string(),
            );
        }
        let changed = match &disk.data {
            None => !stamp.hash.is_empty(),
            Some(data) => file_changed(stamp, &disk.hash, disk.mtime, &data.plan_revisions),
        };
        let mut data = local.clone();
        if changed {
            if let Some(disk_data) = &disk.data {
                data = merge::merge(&stamp.baseline, local, disk_data);
            }
        }
        keep_one_primary(&mut data);
        let previous = disk.data.clone().unwrap_or_default();
        bump_plan_revisions(&mut data, &previous);
        let time = time.max(time.and(disk.mtime));
        let bytes = match commit_user(dir, &data, time) {
            Ok(bytes) => bytes,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        return Ok((
            data.clone(),
            FileStamp {
                baseline: data,
                hash: sha256_hex(&bytes),
                mtime: file_mtime(&dir.join("user.json")),
            },
        ));
    }
    Err(last_error)
}

struct DiskFile {
    hash: String,
    mtime: Option<SystemTime>,
    data: Option<UserData>,
    unreadable: bool,
}

fn inspect(dir: &Path) -> Result<DiskFile, String> {
    let path = dir.join("user.json");
    if !path.is_file() {
        return Ok(DiskFile {
            hash: String::new(),
            mtime: None,
            data: None,
            unreadable: false,
        });
    }
    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
    let hash = sha256_hex(&bytes);
    let mtime = file_mtime(&path);
    match parsed_user(&bytes) {
        Ok(data) => Ok(DiskFile {
            hash,
            mtime,
            data: Some(data),
            unreadable: false,
        }),
        Err(()) => Ok(DiskFile {
            hash,
            mtime,
            data: None,
            unreadable: true,
        }),
    }
}

fn parsed_user(bytes: &[u8]) -> Result<UserData, ()> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| ())?;
    if !value.is_object() {
        return Err(());
    }
    if let Some(version) = value.get("version") {
        let Some(version) = version.as_i64() else {
            return Err(());
        };
        if version > i64::from(crate::model::USER_FILE_VERSION) {
            return Err(());
        }
    }
    let text = String::from_utf8_lossy(bytes);
    let mut data = UserData::from_json_lossy(&text);
    keep_one_primary(&mut data);
    Ok(data)
}

fn commit_user(dir: &Path, data: &UserData, time: Option<SystemTime>) -> Result<Vec<u8>, String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(data).map_err(|error| error.to_string())?;
    let bytes = text.into_bytes();
    let path = dir.join("user.json");
    let backup = dir.join("user.json.bak");
    if path.is_file() {
        std::fs::copy(&path, &backup).map_err(|error| error.to_string())?;
    }
    let tmp = dir.join("user.json.tmp");
    std::fs::write(&tmp, &bytes).map_err(|error| error.to_string())?;
    if let Some(time) = time {
        // Set before the rename, so the file never appears with the current time.
        OpenOptions::new()
            .write(true)
            .open(&tmp)
            .and_then(|file| file.set_modified(time))
            .map_err(|error| error.to_string())?;
    }
    std::fs::rename(&tmp, &path).map_err(|error| error.to_string())?;
    let written = std::fs::read(&path).map_err(|error| error.to_string())?;
    if written != bytes {
        return Err("user.json changed while it was being saved".to_string());
    }
    Ok(bytes)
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

pub(crate) struct UserLock {
    path: PathBuf,
}

impl UserLock {
    pub(crate) fn acquire(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join("user.json.lock");
        let started = std::time::Instant::now();
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|meta| meta.modified())
                        .ok()
                        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                        .is_some_and(|age| age > STALE_LOCK);
                    if stale || started.elapsed() > LOCK_WAIT {
                        let _ = std::fs::remove_file(&path);
                    } else {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }
}

impl Drop for UserLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn keep_one_primary(data: &mut UserData) {
    let mut seen = false;
    for plan in &mut data.plans {
        if plan.is_primary {
            if seen {
                plan.is_primary = false;
            } else {
                seen = true;
            }
        }
    }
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

/// JSON exports omit student details and this device's sync destination.
pub fn export_json(data: &UserData) -> String {
    let mut copy = data.clone();
    copy.preferences.folder_sync_path = None;
    copy.preferences.folder_sync_enabled = false;
    for plan in &mut copy.degree_plans {
        crate::sync::strip_device_fields(plan);
    }
    serde_json::to_string_pretty(&copy).unwrap_or_else(|_| "{}".into())
}

/// Only write to an existing, selected directory. Recreating a missing portal
/// mount could leave a copy inside the sandbox instead of the chosen folder.
pub fn write_folder_copy(local_dir: &Path, data: &UserData) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};

    if !data.preferences.folder_sync_enabled {
        return Ok(());
    }
    let dir = data
        .preferences
        .folder_sync_path
        .as_deref()
        .map(Path::new)
        .filter(|dir| dir.is_absolute())
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "Choose a sync folder"))?;
    if dir.canonicalize()? == local_dir.canonicalize()? {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "Choose a separate folder",
        ));
    }
    // A newer app version may store fields this build would drop.
    match std::fs::read(dir.join("user.json")) {
        Ok(bytes) => {
            if let Err(error @ UserFileError::Newer(_)) = check_user_file(&bytes) {
                return Err(Error::new(ErrorKind::InvalidData, error));
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    // Replace the previous copy only after writing the complete export.
    let tmp = dir.join(format!(".termorganize-{}.tmp", uuid::Uuid::new_v4()));
    let mut file = std::fs::File::create_new(&tmp)?;
    let result = file
        .write_all(export_json(data).as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| std::fs::rename(&tmp, dir.join("user.json")));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

pub fn import_json(text: &str) -> UserData {
    let mut data = UserData::from_json_lossy(text);
    // Older exports can contain a write destination from a different device.
    data.preferences.folder_sync_path = None;
    data.preferences.folder_sync_enabled = false;
    keep_one_primary(&mut data);
    data
}

/// Import a user file and keep this device's folder sync destination.
/// The file's own sync settings are ignored. A file this build cannot read is
/// an error, so the caller keeps its current data.
pub fn import_json_keeping_device_sync(
    text: &str,
    local: &UserData,
) -> Result<UserData, UserFileError> {
    check_user_file(text.as_bytes())?;
    let mut data = import_json(text);
    data.preferences.folder_sync_path = local.preferences.folder_sync_path.clone();
    data.preferences.folder_sync_enabled = local.preferences.folder_sync_enabled;
    Ok(data)
}

/// Why an imported file or folder copy cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserFileError {
    Malformed,
    /// The file's `version` is higher than this build understands.
    Newer(i64),
}

impl std::fmt::Display for UserFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed => write!(f, "the file is not valid Term Organize data"),
            Self::Newer(version) => write!(f, "the file has unknown newer version {version}"),
        }
    }
}

impl std::error::Error for UserFileError {}

/// Accept an imported file or folder copy only when this build understands its
/// `version` (a missing one is accepted) and it holds user data. Every
/// recognized list must be an array, and the schedule or degree plan list must
/// be present. Schedules and degree plans that are all unreadable are refused.
/// Loading any other file would replace the current plans with nothing.
pub fn check_user_file(bytes: &[u8]) -> Result<(), UserFileError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| UserFileError::Malformed)?;
    let object = value.as_object().ok_or(UserFileError::Malformed)?;
    if let Some(version) = object.get("version") {
        let version = version.as_i64().ok_or(UserFileError::Malformed)?;
        if version > i64::from(crate::model::USER_FILE_VERSION) {
            return Err(UserFileError::Newer(version));
        }
    }
    let data = UserData::from_json_lossy(&String::from_utf8_lossy(bytes));
    for key in [
        "saved",
        "recents",
        "watchlist",
        "searchHistory",
        "dismissedEquivalences",
    ] {
        if object.get(key).is_some_and(|list| !list.is_array()) {
            return Err(UserFileError::Malformed);
        }
    }
    let mut has_plan_list = false;
    for (key, decoded) in [
        ("plans", data.plans.len()),
        ("degreePlans", data.degree_plans.len()),
    ] {
        let Some(list) = object.get(key) else {
            continue;
        };
        let list = list.as_array().ok_or(UserFileError::Malformed)?;
        if !list.is_empty() && decoded == 0 {
            return Err(UserFileError::Malformed);
        }
        has_plan_list = true;
    }
    if has_plan_list {
        Ok(())
    } else {
        Err(UserFileError::Malformed)
    }
}

/// Load the data for a launch or a background seat check. A more recent folder
/// copy replaces the local plans. Saving those plans or adjusted credits keeps the
/// modified time of the copy they came from, so the save does not hide a folder
/// copy that arrives or becomes readable later.
pub fn load_for_launch(
    dir: &Path,
    index: &CatalogIndex,
) -> (UserData, FileStamp, Option<UserFileError>) {
    let (mut local, mut stamp) = load_stamped(dir);
    let (mut data, folder_time, refused) = pull_folder_copy(dir, local.clone());
    for data in [&mut local, &mut data] {
        data.preferences
            .selected_term_code
            .get_or_insert_with(|| index.catalog.term.code.clone());
    }
    planlogic::clamp_saved_credits(&mut data, index);
    if data != local {
        let time = folder_time.or(stamp.mtime);
        if let Ok((saved, next)) = save_merging_at(dir, &data, &stamp, time) {
            data = saved;
            stamp = next;
        }
    }
    (data, stamp, refused)
}

/// Run one background seat check. `check` gets the watchlist and returns it with
/// new results, or `None` when there are none to save. Results are saved without
/// changing the modified time of `user.json`, because they are not plan edits.
pub fn run_seat_check(
    dir: &Path,
    index: &CatalogIndex,
    check: impl FnOnce(&[WatchItem]) -> Option<Vec<WatchItem>>,
) -> Result<(), String> {
    let (mut data, stamp, _) = load_for_launch(dir, index);
    match check(&data.watchlist) {
        Some(watchlist) if watchlist != data.watchlist => data.watchlist = watchlist,
        _ => return Ok(()),
    }
    save_merging_at(dir, &data, &stamp, stamp.mtime).map(|_| ())
}

/// Choose the data to use at launch. A valid folder copy replaces `local` when
/// it was modified after the local `user.json`, and its modified time is
/// returned. The error says why a copy was refused, and `local` is then returned
/// unchanged. A copy from a newer app version is reported whatever its age,
/// because [`write_folder_copy`] will not replace it.
pub fn pull_folder_copy(
    local_dir: &Path,
    local: UserData,
) -> (UserData, Option<SystemTime>, Option<UserFileError>) {
    let prefs = &local.preferences;
    let Some(dir) = prefs
        .folder_sync_path
        .as_deref()
        .filter(|_| prefs.folder_sync_enabled)
    else {
        return (local, None, None);
    };
    let remote = Path::new(dir).join("user.json");
    // Read the time first. If the copy is replaced in between, the next launch
    // still sees the replacement as more recent.
    let remote_time = file_mtime(&remote);
    let Ok(bytes) = std::fs::read(&remote) else {
        return (local, None, None);
    };
    let pull = should_pull_folder(remote_time, file_mtime(&local_dir.join("user.json")));
    match check_user_file(&bytes) {
        Err(error @ UserFileError::Newer(_)) => return (local, None, Some(error)),
        _ if !pull => return (local, None, None),
        Err(error) => return (local, None, Some(error)),
        Ok(()) => {}
    }
    let mut data = import_folder_json(&String::from_utf8_lossy(&bytes), &local);
    keep_latest_seat_results(&mut data.watchlist, &local.watchlist);
    data.preferences.color_scheme = local.preferences.color_scheme;
    data.preferences.seat_check_minutes = local.preferences.seat_check_minutes;
    data.preferences.folder_sync_enabled = true;
    data.preferences.folder_sync_path = local.preferences.folder_sync_path;
    (data, remote_time, None)
}

/// Keep this computer's seat results where they are more recent than the folder
/// copy's, so a pull does not repeat an alert that was already shown.
fn keep_latest_seat_results(pulled: &mut [WatchItem], local: &[WatchItem]) {
    for item in pulled {
        let Some(mine) = local.iter().find(|mine| mine.id() == item.id()) else {
            continue;
        };
        if mine.last_checked_at > item.last_checked_at {
            item.last_seats_remaining = mine.last_seats_remaining;
            item.last_waitlist_remaining = mine.last_waitlist_remaining;
            item.seat_capacity = mine.seat_capacity;
            item.last_checked_at = mine.last_checked_at;
            item.last_notified_at = mine.last_notified_at;
        }
    }
}

/// Restore device-only fields from the matching local plan on a folder pull.
pub fn import_folder_json(text: &str, local: &UserData) -> UserData {
    let mut data = import_json(text);
    for plan in &mut data.degree_plans {
        plan.imported_from = None;
        if let Some(mine) = local.degree_plans.iter().find(|p| p.id == plan.id) {
            plan.imported_from = mine.imported_from.clone();
            plan.student_name = mine.student_name.clone().or(plan.student_name.take());
            plan.student_id = mine.student_id.clone().or(plan.student_id.take());
        }
    }
    data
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
    fn exports_keep_folder_and_import_paths_on_this_device() {
        let mut data = UserData::default();
        data.preferences.folder_sync_enabled = true;
        data.preferences.folder_sync_path = Some("/home/fixture/Sync".into());
        let mut plan = student_plan("Plan", Some(("Private name", "Private ID")));
        plan.imported_from = Some("/home/fixture/audit.pdf".into());
        data.degree_plans.push(plan);
        let original = data.clone();

        let text = export_json(&data);
        assert!(!text.contains("folderSyncPath"));
        assert!(!text.contains("importedFrom"));
        assert!(!text.contains("/home/fixture"));
        assert!(!text.contains("Private"));
        let copy: UserData = serde_json::from_str(&text).unwrap();
        assert!(!copy.preferences.folder_sync_enabled);
        assert_eq!(copy.degree_plans[0].name, "Plan");
        assert_eq!(data, original);
    }

    #[test]
    fn old_preferences_cannot_reenable_student_exports() {
        let data = UserData::from_json_lossy(r#"{"preferences":{"includeStudentInExport":true}}"#);
        assert!(!serde_json::to_string(&data)
            .unwrap()
            .contains("includeStudentInExport"));
    }

    #[test]
    fn importing_legacy_json_cannot_enable_folder_writes() {
        let imported = import_json(
            r#"{"preferences":{"folderSyncEnabled":true,"folderSyncPath":"/home/fixture"}}"#,
        );
        assert_eq!(imported.preferences.folder_sync_path, None);
        assert!(!imported.preferences.folder_sync_enabled);
    }

    #[test]
    fn import_keeps_the_local_sync_destination() {
        let mut local = UserData::default();
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some("/home/local/Sync".into());
        let imported = import_json_keeping_device_sync(
            r#"{"preferences":{"folderSyncEnabled":true,"folderSyncPath":"/other/device"},"degreePlans":[]}"#,
            &local,
        )
        .unwrap();
        assert_eq!(
            imported.preferences.folder_sync_path.as_deref(),
            Some("/home/local/Sync")
        );
        assert!(imported.preferences.folder_sync_enabled);
        let cleared = import_json_keeping_device_sync(
            r#"{"preferences":{"folderSyncEnabled":true,"folderSyncPath":"/other/device"},"degreePlans":[]}"#,
            &UserData::default(),
        )
        .unwrap();
        assert_eq!(cleared.preferences.folder_sync_path, None);
        assert!(!cleared.preferences.folder_sync_enabled);
    }

    /// JSON objects that would load without schedules or degree plans.
    const NOT_USER_DATA: [&str; 11] = [
        "{}",
        r#"{"version":1}"#,
        r#"{"theme":"dark","window":{"width":900}}"#,
        r#"{"preferences":{"theme":"dark"}}"#,
        r#"{"version":1,"degreePlans":"x"}"#,
        r#"{"degreePlans":[],"plans":{}}"#,
        r#"{"degreePlans":[],"searchHistory":null}"#,
        r#"{"saved":[],"degreePlans":[1,"x"]}"#,
        r#"{"saved":[1,2]}"#,
        r#"{"saved":[]}"#,
        r#"{"searchHistory":["x"]}"#,
    ];

    fn newer_file() -> String {
        let version = crate::model::USER_FILE_VERSION + 1;
        format!(r#"{{"version":{version},"degreePlans":[],"future":"kept"}}"#)
    }

    #[test]
    fn import_rejects_malformed_and_newer_version_files() {
        let newer = i64::from(crate::model::USER_FILE_VERSION) + 1;
        let local = UserData::default();
        let import = |text: &str| import_json_keeping_device_sync(text, &local);
        for text in ["", "not json", "[]", "null", r#"{"version":"new"}"#]
            .into_iter()
            .chain(NOT_USER_DATA)
        {
            assert_eq!(import(text), Err(UserFileError::Malformed), "{text}");
        }
        assert_eq!(import(&newer_file()), Err(UserFileError::Newer(newer)));
        assert!(import(r#"{"version":1,"degreePlans":[]}"#).is_ok());
        assert!(import(r#"{"degreePlans":[]}"#).is_ok());
        assert!(import(&export_json(&local)).is_ok());
    }

    #[test]
    fn import_keeps_readable_plans_beside_unreadable_entries() {
        let mut other = UserData::default();
        other.degree_plans.push(degree("Readable"));
        let mut file = serde_json::to_value(&other).unwrap();
        file["degreePlans"].as_array_mut().unwrap().push(1.into());
        file["recents"] = serde_json::json!([1]);
        let data = import_json_keeping_device_sync(&file.to_string(), &UserData::default());
        let plans = data.unwrap().degree_plans;
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].name, "Readable");
    }

    /// A profile with one plan and folder sync on, plus its sync folder.
    fn synced_profile() -> (PathBuf, PathBuf, UserData) {
        let local = temp_dir("pull-local");
        let folder = temp_dir("pull-folder");
        let mut data = UserData::default();
        data.preferences.folder_sync_enabled = true;
        data.preferences.folder_sync_path = Some(folder.to_str().unwrap().into());
        data.degree_plans.push(degree("Local plan"));
        save_user(&local, &data).unwrap();
        (local, folder, data)
    }

    fn pull(dir: &Path, local: UserData) -> (UserData, Option<UserFileError>) {
        let (data, _, refused) = pull_folder_copy(dir, local);
        (data, refused)
    }

    fn one_course_index() -> CatalogIndex {
        CatalogIndex::build(
            serde_json::from_value(serde_json::json!({
                "version": 1,
                "term": {"code": "202710", "bannerDescription": "Fall 2026 Semester"},
                "generatedAt": 0.0,
                "sectionsUpdatedAt": 0.0,
                "courses": [{
                    "subject": "CS", "number": "8982", "title": "Readings",
                    "description": "", "minCredits": 1.0, "maxCredits": 4.0,
                    "attributes": [], "sectionRange": [0, 0]
                }],
                "sections": [], "subjects": [], "attributes": [], "campuses": []
            }))
            .unwrap(),
        )
    }

    fn write_aged(path: &Path, text: &str, time: SystemTime) {
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn launch_loads_only_a_valid_folder_copy_with_a_later_time() {
        let (local, folder, mut data) = synced_profile();
        data.preferences.color_scheme = Some("dark".into());
        let copy = folder.join("user.json");
        let later = SystemTime::now() + Duration::from_secs(60);
        let earlier = SystemTime::now() - Duration::from_secs(3600);
        assert_eq!(pull(&local, data.clone()), (data.clone(), None));

        for text in ["not json", "[]", r#"{"version":"new"}"#]
            .into_iter()
            .chain(NOT_USER_DATA)
        {
            write_aged(&copy, text, later);
            assert_eq!(
                pull(&local, data.clone()),
                (data.clone(), Some(UserFileError::Malformed)),
                "{text}"
            );
        }

        let mut other = UserData::default();
        other.degree_plans.push(degree("Folder plan"));
        write_aged(&copy, &export_json(&other), earlier);
        assert_eq!(pull(&local, data.clone()), (data.clone(), None));
        write_aged(&copy, &export_json(&other), later);
        let (pulled, refused) = pull(&local, data.clone());
        assert_eq!(refused, None);
        assert_eq!(pulled.degree_plans.len(), 1);
        assert_eq!(pulled.degree_plans[0].name, "Folder plan");
        assert_eq!(pulled.preferences.color_scheme.as_deref(), Some("dark"));
        assert!(pulled.preferences.folder_sync_enabled);
        assert_eq!(
            pulled.preferences.folder_sync_path.as_deref(),
            folder.to_str()
        );

        data.preferences.folder_sync_enabled = false;
        assert_eq!(pull(&local, data.clone()), (data, None));
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn launch_pulls_the_folder_copy_before_saving_adjusted_credits() {
        let (local, folder, _) = synced_profile();
        let index = one_course_index();
        // Both copies store 8 credits for a course that now allows 1 to 4.
        let with_credits = |name: &str| -> DegreePlan {
            let mut plan = serde_json::to_value(degree(name)).unwrap();
            plan["terms"] = serde_json::json!([{
                "season": "fall", "year": 2026,
                "courses": [{
                    "label": "CS 8982", "title": "Readings", "credits": 8.0,
                    "key": {"subject": "CS", "number": "8982"}
                }]
            }]);
            serde_json::from_value(plan).unwrap()
        };
        let (mut mine, _) = load_stamped(&local);
        mine.degree_plans = vec![with_credits("Local plan")];
        let hour = Duration::from_secs(3600);
        let now = SystemTime::now();
        let text = serde_json::to_string(&mine).unwrap();
        write_aged(&local.join("user.json"), &text, now - 2 * hour);
        let mut other = UserData::default();
        other.degree_plans.push(with_credits("Folder plan"));
        write_aged(&folder.join("user.json"), &export_json(&other), now - hour);

        let (data, stamp, refused) = load_for_launch(&local, &index);
        assert_eq!(refused, None);
        assert_eq!(data.degree_plans.len(), 1);
        assert_eq!(data.degree_plans[0].name, "Folder plan");
        assert_eq!(data.degree_plans[0].terms[0].courses[0].credits, 4.0);
        // The adjusted folder plans were saved, and the stamp matches that file.
        assert_eq!(load_stamped(&local).0, data);
        assert!(fold_external(&local, &data, &stamp).unwrap().is_none());
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    fn watched(seats: i32, checked: f64) -> WatchItem {
        serde_json::from_value(serde_json::json!({
            "termCode": "202710", "crn": "12726",
            "courseKey": {"subject": "CS", "number": "3000"},
            "lastSeatsRemaining": seats, "lastCheckedAt": checked
        }))
        .unwrap()
    }

    /// A watched section in both copies. The local file is two hours old.
    fn watching_profile() -> (PathBuf, PathBuf, SystemTime) {
        let (local, folder, mut data) = synced_profile();
        data.watchlist.push(watched(0, 1.0));
        let now = SystemTime::now();
        let text = serde_json::to_string(&data).unwrap();
        let old = now - Duration::from_secs(7200);
        write_aged(&local.join("user.json"), &text, old);
        (local, folder, now)
    }

    fn folder_plan_copy() -> String {
        let mut other = UserData::default();
        other.degree_plans.push(degree("Folder plan"));
        other.watchlist.push(watched(0, 1.0));
        export_json(&other)
    }

    #[test]
    fn a_seat_check_keeps_a_more_recent_folder_copy() {
        let (local, folder, now) = watching_profile();
        let index = one_course_index();
        let copy = folder.join("user.json");
        let hour = Duration::from_secs(3600);
        write_aged(&copy, &folder_plan_copy(), now - hour);
        run_seat_check(&local, &index, |items| {
            assert_eq!(items.len(), 1);
            Some(vec![watched(3, 2.0)])
        })
        .unwrap();
        let (data, _, _) = load_for_launch(&local, &index);
        assert_eq!(names(&data), ["Folder plan"]);
        assert_eq!(data.watchlist, [watched(3, 2.0)]);

        // A copy saved before the check but delivered after it is still pulled.
        // It does not undo the seat result.
        let text = folder_plan_copy().replace("Folder plan", "Later plan");
        write_aged(&copy, &text, now - hour / 2);
        let (data, _, _) = load_for_launch(&local, &index);
        assert_eq!(names(&data), ["Later plan"]);
        assert_eq!(data.watchlist, [watched(3, 2.0)]);
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn a_seat_check_without_the_folder_does_not_hide_its_copy() {
        let (local, folder, now) = watching_profile();
        let index = one_course_index();
        fs::remove_dir_all(&folder).unwrap();
        run_seat_check(&local, &index, |_| Some(vec![watched(3, 2.0)])).unwrap();
        let (saved, _) = load_stamped(&local);
        assert_eq!(names(&saved), ["Local plan"]);
        assert_eq!(saved.watchlist, [watched(3, 2.0)]);

        fs::create_dir(&folder).unwrap();
        let hour = Duration::from_secs(3600);
        write_aged(&folder.join("user.json"), &folder_plan_copy(), now - hour);
        let (data, _, _) = load_for_launch(&local, &index);
        assert_eq!(names(&data), ["Folder plan"]);
        assert_eq!(data.watchlist, [watched(3, 2.0)]);
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn a_seat_check_without_new_results_leaves_the_file_alone() {
        let (local, folder, _) = watching_profile();
        let index = one_course_index();
        let path = local.join("user.json");
        let before = (fs::read(&path).unwrap(), file_mtime(&path));
        run_seat_check(&local, &index, |items| Some(items.to_vec())).unwrap();
        run_seat_check(&local, &index, |_| None).unwrap();
        assert_eq!((fs::read(&path).unwrap(), file_mtime(&path)), before);
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn a_folder_copy_from_a_newer_version_is_never_replaced() {
        let (local, folder, data) = synced_profile();
        let copy = folder.join("user.json");
        let text = newer_file();
        for time in [
            SystemTime::now() + Duration::from_secs(60),
            SystemTime::now() - Duration::from_secs(3600),
        ] {
            write_aged(&copy, &text, time);
            let (kept, refused) = pull(&local, data.clone());
            assert_eq!(kept, data);
            assert!(matches!(refused, Some(UserFileError::Newer(_))));
            let error = write_folder_copy(&local, &data).unwrap_err();
            let reason = error
                .get_ref()
                .and_then(|e| e.downcast_ref::<UserFileError>());
            assert!(matches!(reason, Some(UserFileError::Newer(_))));
            assert_eq!(fs::read_to_string(&copy).unwrap(), text);
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        }
        // Once that copy is moved away, writes resume.
        fs::remove_file(&copy).unwrap();
        write_folder_copy(&local, &data).unwrap();
        assert!(fs::read_to_string(&copy).unwrap().contains("Local plan"));
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn sync_reports_unavailable_folders_and_failed_writes() {
        let local = temp_dir("local");
        let folder = temp_dir("sync");
        let mut data = UserData::default();
        data.preferences.folder_sync_enabled = true;
        assert!(write_folder_copy(&local, &data).is_err());
        data.preferences.folder_sync_path = Some(local.to_str().unwrap().into());
        assert!(write_folder_copy(&local, &data).is_err());
        let blocked = local.join("file");
        fs::write(&blocked, b"keep").unwrap();
        data.preferences.folder_sync_path = Some(blocked.to_str().unwrap().into());
        assert!(write_folder_copy(&local, &data).is_err());
        assert_eq!(fs::read(blocked).unwrap(), b"keep");

        data.preferences.folder_sync_path = Some(folder.to_str().unwrap().into());
        fs::create_dir(folder.join("user.json")).unwrap();
        assert!(write_folder_copy(&local, &data).is_err());
        assert!(folder.join("user.json").is_dir());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn sync_only_writes_a_redacted_copy_when_enabled() {
        let local = temp_dir("profile");
        let folder = temp_dir("copy");
        let mut data = UserData::default();
        data.preferences.folder_sync_path = Some(folder.to_str().unwrap().into());
        data.degree_plans
            .push(student_plan("Plan", Some(("Private name", "Private ID"))));
        let file = folder.join("user.json");
        write_folder_copy(&local, &data).unwrap();
        assert!(!file.exists());
        data.preferences.folder_sync_enabled = true;
        write_folder_copy(&local, &data).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("Private"));
        assert!(!text.contains("folderSyncPath"));
        assert!(!text.contains(folder.to_str().unwrap()));
        assert_eq!(import_json(&text).degree_plans[0].name, "Plan");
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn folder_import_keeps_local_student_info() {
        let mut ada = student_plan("Ada plan", Some(("Ada", "001")));
        ada.imported_from = Some("fixture.pdf".into());
        let bob = student_plan("Bob plan", Some(("Bob", "002")));
        let folder_only = student_plan("Folder only", None);
        let local = UserData {
            degree_plans: vec![ada.clone(), bob.clone()],
            ..UserData::default()
        };
        let mut shared = local.clone();
        shared.degree_plans.push(folder_only.clone());
        let folder = export_json(&shared);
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
        assert_eq!(find(&ada.id).imported_from.as_deref(), Some("fixture.pdf"));
        assert_eq!(find(&bob.id).student_name.as_deref(), Some("Bob"));
        assert_eq!(find(&bob.id).student_id.as_deref(), Some("002"));
        assert_eq!(find(&folder_only.id).student_name, None);
        assert_eq!(find(&folder_only.id).student_id, None);
    }

    #[test]
    fn folder_import_keeps_folder_student_info_when_local_has_none() {
        let mut plan = student_plan("Plan", Some(("Folder", "F-1")));
        // Older copies could include these fields.
        let folder = serde_json::to_string(&UserData {
            degree_plans: vec![plan.clone()],
            ..UserData::default()
        })
        .unwrap();
        plan.student_name = None;
        plan.student_id = None;
        let local = UserData {
            degree_plans: vec![plan],
            ..UserData::default()
        };
        let imported = import_folder_json(&folder, &local);
        assert_eq!(
            imported.degree_plans[0].student_name.as_deref(),
            Some("Folder")
        );
        assert_eq!(imported.degree_plans[0].student_id.as_deref(), Some("F-1"));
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
