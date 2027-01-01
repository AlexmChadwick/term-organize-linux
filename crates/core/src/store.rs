//! JSON user data under the XDG data directory, with one primary schedule and degree plan.
//!
//! The Flatpak app writes under `~/.var/app/org.termorganize.TermOrganize/data/termorganize`
//! because that is `$XDG_DATA_HOME/termorganize` inside the sandbox. A native or AppImage
//! build uses `$XDG_DATA_HOME/termorganize` or `~/.local/share/termorganize`. When
//! `TERMORGANIZE_DATA` is unset, [`data_dir`] uses whichever of those already has
//! `user.json` (the newer file if both do).

use crate::merge;
use crate::model::{DegreePlan, UserData};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const FLATPAK_APP_ID: &str = "org.termorganize.TermOrganize";
const LOCK_WAIT: Duration = Duration::from_secs(5);
const STALE_LOCK: Duration = Duration::from_secs(30);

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
/// has invalid data containers, or uses an unsupported file version is an
/// error. Callers must not replace that file.
pub fn load_user_checked(dir: &Path) -> Result<UserData, String> {
    let path = dir.join("user.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UserData::default());
        }
        Err(error) => {
            return Err(format!("{} could not be read ({error})", path.display()));
        }
    };
    parse_user_text(UserSource::Local(&path), &text)
}

enum UserSource<'a> {
    Local(&'a Path),
    Backup,
    Folder,
}

// External replacements must recover at least one entry from each nonempty list.
fn parse_user_text(input: UserSource<'_>, text: &str) -> Result<UserData, String> {
    let source = match input {
        UserSource::Local(path) => path.display().to_string(),
        UserSource::Backup => "The backup".into(),
        UserSource::Folder => "The folder copy".into(),
    };
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("{source} is malformed JSON ({error})"))?;
    let Some(object) = value.as_object() else {
        return Err(format!("{source} is malformed JSON (expected an object)"));
    };
    let version = UserData::checked_version(object.get("version"))
        .map_err(|reason| format!("{source} is invalid ({reason})"))?;
    let external = !matches!(input, UserSource::Local(_));
    let mut data = UserData::from_object_lossy(object, version);
    let mut has_collection = false;
    for (key, recovered) in [
        ("saved", data.saved.len()),
        ("recents", data.recents.len()),
        ("plans", data.plans.len()),
        ("watchlist", data.watchlist.len()),
        ("searchHistory", data.search_history.len()),
        ("degreePlans", data.degree_plans.len()),
        ("dismissedEquivalences", data.dismissed_equivalences.len()),
    ] {
        if let Some(items) = object.get(key) {
            let Some(items) = items.as_array() else {
                return Err(format!("{source} is invalid ({key} must be an array)"));
            };
            has_collection = true;
            if external && !items.is_empty() && recovered == 0 {
                return Err(format!("{source} is invalid ({key} has no readable items)"));
            }
        }
    }
    for key in ["preferences", "planRevisions"] {
        if object.get(key).is_some_and(|value| !value.is_object()) {
            return Err(format!("{source} is invalid ({key} must be an object)"));
        }
    }
    // Older local files can contain just settings. An external replacement
    // must identify at least one data collection, even for an empty backup.
    if !has_collection && external {
        return Err(format!("{source} has no Term Organize data collections"));
    }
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
    commit_user(dir, &data).map(|_| ())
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
        let bytes = match commit_user(dir, &data) {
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
    let data = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| parse_user_text(UserSource::Local(&path), text).ok());
    Ok(DiskFile {
        hash,
        mtime,
        unreadable: data.is_none(),
        data,
    })
}

fn commit_user(dir: &Path, data: &UserData) -> Result<Vec<u8>, String> {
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

pub fn export_json(data: &UserData, include_student: bool) -> String {
    let mut copy = data.clone();
    if !include_student {
        for plan in &mut copy.degree_plans {
            crate::sync::strip_device_fields(plan);
        }
    }
    let Ok(mut value) = serde_json::to_value(copy) else {
        return "{}".into();
    };
    if let Some(prefs) = value["preferences"].as_object_mut() {
        prefs.remove("includeStudentInExport");
        prefs.remove("folderSyncEnabled");
        prefs.remove("folderSyncPath");
    }
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into())
}

pub fn import_json(text: &str) -> Result<UserData, String> {
    let mut data = parse_user_text(UserSource::Backup, text)?;
    // The app immediately saves a restore. A backup cannot select a write
    // destination or opt this device into disclosing student info.
    data.preferences.include_student_in_export = false;
    data.preferences.folder_sync_enabled = false;
    data.preferences.folder_sync_path = None;
    Ok(data)
}

/// The caller adopts the restored data and its stamp only after a successful save.
pub fn restore_backup(
    dir: &Path,
    path: &Path,
    stamp: &FileStamp,
) -> Result<(UserData, FileStamp), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("Could not read the backup ({error})"))?;
    let imported = import_json(&text)?;
    save_merging(dir, &imported, stamp)
}

/// Older folder copies may still contain another device's PDF metadata.
/// Only local values from the same plan ID may survive a pull.
pub fn import_folder_json(text: &str, local: &UserData) -> Result<UserData, String> {
    let mut data = parse_user_text(UserSource::Folder, text)?;
    let shared = crate::sync::SyncedPreferences::from_app(&data.preferences);
    data.preferences = shared.applied(&local.preferences);
    for plan in &mut data.degree_plans {
        let mine = local.degree_plans.iter().find(|p| p.id == plan.id);
        crate::sync::restore_device_fields(plan, mine);
    }
    Ok(data)
}

fn sync_folder(data: &UserData) -> Option<&Path> {
    let prefs = &data.preferences;
    if !prefs.folder_sync_enabled {
        return None;
    }
    prefs.folder_sync_path.as_deref().map(Path::new)
}

/// A rejected copy must survive later local edits, including preference changes.
#[derive(Default)]
pub struct FolderSync {
    paused: BTreeMap<PathBuf, String>,
    notice: Option<String>,
}

impl FolderSync {
    /// Settings can reopen or switch back to a paused folder after the toast is gone.
    pub fn pause_reason(&self, data: &UserData) -> Option<&str> {
        self.paused.get(sync_folder(data)?).map(String::as_str)
    }

    pub fn pull(&mut self, dir: &Path, data: &mut UserData) -> Result<(), String> {
        let Some(folder) = sync_folder(data).map(Path::to_owned) else {
            return Ok(());
        };
        // Local edits can make a rejected copy look older on the next launch.
        // Validate it before allowing writes, but only adopt a newer copy.
        match read_folder(&folder, data) {
            Ok(found) => {
                self.paused.remove(&folder);
                if let Some((time, imported)) = found {
                    if should_pull_folder(Some(time), user_file_mtime(dir)) {
                        *data = imported;
                    }
                }
                Ok(())
            }
            Err(error) => {
                self.paused.insert(folder, error.clone());
                Err(error)
            }
        }
    }

    /// Commit locally first. A paused or unavailable folder cannot prevent a local save.
    pub fn save(
        &mut self,
        dir: &Path,
        local: &UserData,
        stamp: &FileStamp,
    ) -> Result<(UserData, FileStamp), String> {
        let (data, stamp) = save_merging(dir, local, stamp)?;
        if let Some(folder) = sync_folder(&data).filter(|folder| !self.paused.contains_key(*folder))
        {
            // Check before every write. Sync may have been enabled after launch,
            // or a newer client may have replaced the copy since the last save.
            match read_folder(folder, &data) {
                Ok(_) => {
                    let _ = std::fs::create_dir_all(folder);
                    let _ = std::fs::write(folder.join("user.json"), export_json(&data, false));
                }
                Err(error) => {
                    self.paused.insert(folder.to_owned(), error.clone());
                    self.notice = Some(error);
                }
            }
        }
        Ok((data, stamp))
    }

    /// Why a save just paused a folder, returned once. A failed pull reports its own error.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }
}

fn read_folder(folder: &Path, data: &UserData) -> Result<Option<(SystemTime, UserData)>, String> {
    let remote = folder.join("user.json");
    let remote_time = match std::fs::metadata(&remote).and_then(|m| m.modified()) {
        Ok(time) => time,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not check the folder copy ({error})")),
    };
    let text = std::fs::read_to_string(remote)
        .map_err(|error| format!("Could not read the folder copy ({error})"))?;
    Ok(Some((remote_time, import_folder_json(&text, data)?)))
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

    fn redacted_outputs(data: &UserData) -> [String; 5] {
        use crate::{degree_format, sync};

        let plan = &data.degree_plans[0];
        let entity = sync::Entity::DegreePlan(plan.clone());
        let payload = sync::payload_for(&entity, &BTreeMap::new()).unwrap();
        let record = sync::export_snapshot(data)
            .into_iter()
            .find(|record| record.kind == "degree")
            .unwrap();
        [
            export_json(data, false),
            degree_format::text(plan, 0, false),
            degree_format::pdf_text(&degree_format::pdf(plan, 0, false)),
            String::from_utf8(payload).unwrap(),
            record.payload.to_string(),
        ]
    }

    #[test]
    fn student_name_and_id_columns_stay_private_on_parse_and_restore() {
        for program in [
            "CS    Student Name : Ada    Student ID : 123",
            "CSSTUDENT\t  NAME: AdaStudentID: 123",
            "CS StudentName : Ada Student ID: 123",
        ] {
            let header = format!("Plan Name: Fall\nProgram: {program}");
            let plan = crate::degree_format::parse(&header, Some("PRIVATE_FILE.pdf"))
                .unwrap()
                .plan;
            assert_eq!(plan.student_name.as_deref(), Some("Ada"));
            assert_eq!(plan.student_id.as_deref(), Some("123"));
            let fresh = UserData {
                degree_plans: vec![plan],
                ..UserData::default()
            };
            let legacy = serde_json::json!({"degreePlans": [{
                "name": "Fall", "program": program, "importedFrom": "PRIVATE_FILE.pdf"
            }]})
            .to_string();
            let restored = import_json(&legacy).unwrap();
            assert_eq!(restored.degree_plans[0].student_name, None);
            assert_eq!(restored.degree_plans[0].student_id, None);
            assert_eq!(fresh.degree_plans[0].program.as_deref(), Some("CS"));
            assert_eq!(restored.degree_plans[0].program.as_deref(), Some(program));
            for data in [fresh, restored, UserData::from_json_lossy(&legacy)] {
                for output in redacted_outputs(&data) {
                    assert!(output.contains("CS"));
                    assert!(!output.contains("Ada"));
                    assert!(!output.contains("PRIVATE_FILE"));
                    assert!(!output.to_ascii_lowercase().contains("student"));
                }
            }
        }
    }

    #[test]
    fn restored_headers_with_invisible_student_labels_stay_private() {
        use crate::degree_format;

        for mark in ['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}'] {
            let name = format!("Fall Student{mark}ID: PRIVATE_ID");
            let program = format!("CS Stu{mark}dent N{mark}ame: PRIVATE_NAME");
            let backup = serde_json::json!({"degreePlans": [{"name": name, "program": program}]});
            let data = import_json(&backup.to_string()).unwrap();
            let plan = &data.degree_plans[0];
            assert_eq!(plan.name, name);
            assert_eq!(plan.program.as_deref(), Some(program.as_str()));
            assert_eq!(degree_format::pdf_filename(plan, false), "Fall.pdf");
            assert_eq!(
                degree_format::pdf_filename(plan, true),
                format!("{name}.pdf")
            );
            for output in redacted_outputs(&data) {
                assert!(output.contains("Fall"));
                assert!(output.contains("CS"));
                assert!(!output.contains("PRIVATE_"));
            }
            let full = export_json(&data, true);
            assert!(full.contains(&name));
            assert!(full.contains(&program));
            let shared = export_json(&data, false);
            assert_eq!(
                import_folder_json(&shared, &data).unwrap().degree_plans,
                data.degree_plans
            );
        }
    }

    #[test]
    fn legacy_student_suffixes_stay_local_after_load_and_restore() {
        let fixture = r#"{"degreePlans":[{
            "name":"Fall StudentID: PRIVATE_ID",
            "program":"Honors Program: RoboticsStudent : PRIVATE_NAME",
            "importedFrom":"PRIVATE_FILE.pdf"
        }]}"#;
        let dir = temp_dir("legacy-headers");
        fs::write(dir.join("user.json"), fixture).unwrap();
        let checked = load_user_checked(&dir).unwrap();
        let (stamped, _) = load_stamped(&dir);
        fs::remove_dir_all(dir).unwrap();
        let restored = import_json(fixture).unwrap();
        for data in [&checked, &stamped, &restored] {
            let plan = &data.degree_plans[0];
            assert_eq!(plan.name, "Fall StudentID: PRIVATE_ID");
            assert_eq!(
                plan.program.as_deref(),
                Some("Honors Program: RoboticsStudent : PRIVATE_NAME")
            );
            assert_eq!(crate::degree_format::export_name(plan, false), "Fall");
            assert_eq!(plan.student_name, None);
            assert_eq!(plan.student_id, None);
            assert_eq!(plan.imported_from.as_deref(), Some("PRIVATE_FILE.pdf"));
        }

        // Also cover a legacy plan that has not yet gone through the store.
        for data in [
            checked,
            stamped,
            restored,
            UserData::from_json_lossy(fixture),
        ] {
            for output in redacted_outputs(&data) {
                assert!(output.contains("Fall"));
                assert!(output.contains("Honors Program: Robotics"));
                assert!(!output.contains("PRIVATE_"));
            }
        }
    }

    #[test]
    fn pdf_identity_and_export_consent_stay_local() {
        let mut plan = student_plan("Plan", Some(("TEST_NAME", "TEST_ID")));
        plan.imported_from = Some("TEST_NAME_TEST_ID.pdf".into());
        let mut local = UserData {
            degree_plans: vec![plan.clone()],
            ..UserData::default()
        };
        let mut remote = local.clone();
        remote.preferences.include_student_in_export = true;
        let shared = export_json(&remote, false);
        assert!(!shared.contains("TEST_NAME"));
        assert!(!shared.contains("TEST_ID"));
        assert_eq!(crate::sync::synced_form(&plan).imported_from, None);
        assert!(
            !import_json(&shared)
                .unwrap()
                .preferences
                .include_student_in_export
        );
        let full = export_json(&remote, true);
        assert!(full.contains("TEST_NAME_TEST_ID.pdf"));
        let legacy = serde_json::to_string(&remote).unwrap();
        assert!(
            !import_json(&legacy)
                .unwrap()
                .preferences
                .include_student_in_export
        );
        let pulled = import_folder_json(&legacy, &local).unwrap();
        assert!(!pulled.preferences.include_student_in_export);

        local.preferences.include_student_in_export = true;
        let pulled = import_folder_json(&export_json(&UserData::default(), false), &local).unwrap();
        assert!(pulled.preferences.include_student_in_export);
    }

    #[test]
    fn backups_cannot_configure_folder_sync() {
        let mut data = UserData::default();
        data.preferences.folder_sync_enabled = true;
        data.preferences.folder_sync_path = Some("/PRIVATE_FOLDER".into());
        data.preferences.include_student_in_export = true;
        data.preferences.show_weekends = true;
        for include_student in [false, true] {
            let shared = export_json(&data, include_student);
            assert!(!shared.contains("PRIVATE_FOLDER"));
            let value: serde_json::Value = serde_json::from_str(&shared).unwrap();
            let prefs = value["preferences"].as_object().unwrap();
            assert!(!prefs.contains_key("folderSyncEnabled"));
            assert!(!prefs.contains_key("folderSyncPath"));
            assert!(!prefs.contains_key("includeStudentInExport"));
            assert_eq!(prefs["showWeekends"], true);
        }

        let legacy = serde_json::to_string(&data).unwrap();
        let restored = import_json(&legacy).unwrap();
        assert!(!restored.preferences.folder_sync_enabled);
        assert_eq!(restored.preferences.folder_sync_path, None);
        assert!(!restored.preferences.include_student_in_export);
        assert!(restored.preferences.show_weekends);

        let dir = temp_dir("restore");
        save_merging(&dir, &restored, &FileStamp::empty()).unwrap();
        assert_eq!(load_user(&dir).preferences, restored.preferences);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folder_pull_keeps_device_preferences_and_applies_shared_ones() {
        let mut local = UserData::default();
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some("/LOCAL_FOLDER".into());
        local.preferences.color_scheme = Some("dark".into());
        local.preferences.seat_check_minutes = 30;
        let legacy = r#"{"degreePlans":[],"preferences":{
            "folderSyncEnabled":false, "folderSyncPath":"/REMOTE_FOLDER",
            "includeStudentInExport":true, "showWeekends":true
        }}"#;
        let pulled = import_folder_json(legacy, &local).unwrap();
        let mut expected = local.preferences;
        expected.show_weekends = true;
        assert_eq!(pulled.preferences, expected);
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
        let imported = import_folder_json(&folder, &local).unwrap();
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
    fn legacy_folder_metadata_never_fills_missing_local_fields() {
        let mut mine = student_plan("Plan", Some(("LOCAL_NAME", "LOCAL_ID")));
        mine.imported_from = Some("LOCAL_FILE.pdf".into());
        let cleared = degree("Cleared");
        let local = UserData {
            degree_plans: vec![mine.clone(), cleared.clone()],
            ..UserData::default()
        };
        let mut remote = UserData {
            degree_plans: vec![degree("Plan"), cleared, mine.clone()],
            ..UserData::default()
        };
        for plan in &mut remote.degree_plans {
            plan.student_name = Some("REMOTE_NAME".into());
            plan.student_id = Some("REMOTE_ID".into());
            plan.imported_from = Some("REMOTE_FILE.pdf".into());
        }
        remote.degree_plans[2].name = "Renamed".into();
        let legacy = serde_json::to_string(&remote).unwrap();
        let imported = import_folder_json(&legacy, &local).unwrap();
        assert_eq!(imported.degree_plans.len(), 3);
        for plan in &imported.degree_plans[..2] {
            assert_eq!(plan.student_name, None);
            assert_eq!(plan.student_id, None);
            assert_eq!(plan.imported_from, None);
        }
        let matched = &imported.degree_plans[2];
        assert_eq!(matched.name, "Renamed");
        assert_eq!(matched.student_name, mine.student_name);
        assert_eq!(matched.student_id, mine.student_id);
        assert_eq!(matched.imported_from, mine.imported_from);
    }

    fn set_mtime(path: &Path, time: SystemTime) {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn failed_backup_and_newer_folder_imports_leave_local_data_untouched() {
        let dir = temp_dir("failed-import");
        let folder = dir.join("sync");
        fs::create_dir(&folder).unwrap();
        let mut local = UserData::default();
        local.add_degree_plan(degree("Keep this plan"));
        let (mut local, stamp) = save_merging(&dir, &local, &FileStamp::empty()).unwrap();
        local.create_plan("Keep this schedule", "202710");
        local.search_history.push("CS".into());
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        let (mut local, stamp) = save_merging(&dir, &local, &stamp).unwrap();
        let original = fs::read(dir.join("user.json")).unwrap();
        let backup = fs::read(dir.join("user.json.bak")).unwrap();
        assert_ne!(original, backup);
        let remote = folder.join("user.json");
        let newer = stamp.mtime.unwrap() + Duration::from_secs(60);
        let check_disk = || {
            assert_eq!(load_user_checked(&dir).unwrap(), stamp.baseline);
            assert_eq!(fs::read(dir.join("user.json")).unwrap(), original);
            assert_eq!(fs::read(dir.join("user.json.bak")).unwrap(), backup);
        };
        let mut check_rejection = |text: &str, reason: &str| {
            fs::write(&remote, text).unwrap();
            set_mtime(&remote, newer);
            let error = restore_backup(&dir, &remote, &stamp).unwrap_err();
            assert!(error.contains(reason), "{error}");
            check_disk();
            let error = FolderSync::default().pull(&dir, &mut local).unwrap_err();
            assert!(error.contains(reason), "{error}");
            assert_eq!(local, stamp.baseline);
            check_disk();
            assert_eq!(fs::read_to_string(&remote).unwrap(), text);
        };
        for (text, reason) in [
            (r#"{"degreePlans":["#, "malformed JSON"),
            (
                r#"{"degreePlans":[null,{"id":"bad"}]}"#,
                "no readable items",
            ),
            (
                r#"{"saved":[],"watchlist":[null],"searchHistory":[42],"preferences":{}}"#,
                "no readable items",
            ),
            ("[]", "expected an object"),
            ("null", "expected an object"),
            (
                r#"{"version":1,"degreePlans":{}}"#,
                "degreePlans must be an array",
            ),
            (
                r#"{"error":"offline"}"#,
                "no Term Organize data collections",
            ),
            ("{}", "no Term Organize data collections"),
            (r#"{"version":1}"#, "no Term Organize data collections"),
            (
                r#"{"preferences":{},"planRevisions":{}}"#,
                "no Term Organize data collections",
            ),
            (r#"{"version":"1"}"#, "version is not an integer"),
            (
                r#"{"version":999,"degreePlans":[]}"#,
                "unknown newer version",
            ),
        ] {
            check_rejection(text, reason);
        }
        // Change just the version of an otherwise valid snapshot.
        let valid = serde_json::to_value(&stamp.baseline).unwrap();
        for version in [-4_294_967_294_i64, i64::MIN, -1, 0] {
            let mut broken = valid.clone();
            broken["version"] = version.into();
            check_rejection(
                &broken.to_string(),
                &format!("unsupported version {version}"),
            );
        }
        // A valid collection elsewhere must not mask a bad container.
        for (key, container) in [
            ("saved", "an array"),
            ("recents", "an array"),
            ("plans", "an array"),
            ("watchlist", "an array"),
            ("searchHistory", "an array"),
            ("degreePlans", "an array"),
            ("dismissedEquivalences", "an array"),
            ("preferences", "an object"),
            ("planRevisions", "an object"),
        ] {
            let mut broken = valid.clone();
            broken[key] = serde_json::Value::Null;
            check_rejection(&broken.to_string(), &format!("{key} must be {container}"));
            if container == "an array" {
                broken[key] = serde_json::json!([null, 42]);
                check_rejection(&broken.to_string(), &format!("{key} has no readable items"));
            }
        }
        check_rejection(
            r#"{"searchHistory":["CS"],"saved":[{"termCode":"202710","key":{"subject":"CS","number":"2500"},"savedAt":"2026-02-30T12:00:00Z"}]}"#,
            "saved has no readable items",
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_pull_pauses_only_that_folder_until_a_successful_retry() {
        let dir = temp_dir("paused-folder");
        let folder = dir.join("sync");
        fs::create_dir(&folder).unwrap();
        let remote = folder.join("user.json");
        let mut local = UserData::default();
        local.add_degree_plan(degree("Local"));
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        let (mut local, stamp) = save_merging(&dir, &local, &FileStamp::empty()).unwrap();
        let rejected: &[u8] = br#"{"version":2,"degreePlans":[{"name":"Newer"}]}"#;
        fs::write(&remote, rejected).unwrap();
        set_mtime(&remote, stamp.mtime.unwrap() + Duration::from_secs(60));

        let mut sync = FolderSync::default();
        assert!(sync
            .pull(&dir, &mut local)
            .unwrap_err()
            .contains("newer version"));
        assert!(sync.pause_reason(&local).unwrap().contains("newer version"));
        local.preferences.include_student_in_export = true;
        let (mut local, stamp) = sync.save(&dir, &local, &stamp).unwrap();
        assert_eq!(load_user_checked(&dir).unwrap(), local);
        assert!(local.preferences.include_student_in_export);
        assert_eq!(names(&local), ["Local"]);
        assert_eq!(fs::read(&remote).unwrap(), rejected);

        // A restart after a local save must not authorize the now older file.
        set_mtime(&remote, stamp.mtime.unwrap() - Duration::from_secs(60));
        let mut sync = FolderSync::default();
        assert!(sync.pull(&dir, &mut local).is_err());
        let other = dir.join("other");
        local.preferences.folder_sync_path = Some(other.display().to_string());
        let (mut local, stamp) = sync.save(&dir, &local, &stamp).unwrap();
        assert_eq!(sync.pause_reason(&local), None);
        assert_eq!(
            fs::read_to_string(other.join("user.json")).unwrap(),
            export_json(&local, false)
        );
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        let (local, stamp) = sync.save(&dir, &local, &stamp).unwrap();
        assert!(sync.pause_reason(&local).unwrap().contains("newer version"));
        assert_eq!(fs::read(&remote).unwrap(), rejected);

        let repaired = r#"{"degreePlans":[{"name":"Recovered"}]}"#;
        fs::write(&remote, repaired).unwrap();
        let (mut local, stamp) = sync.save(&dir, &local, &stamp).unwrap();
        assert_eq!(fs::read_to_string(&remote).unwrap(), repaired);
        set_mtime(&remote, stamp.mtime.unwrap() + Duration::from_secs(60));
        sync.pull(&dir, &mut local).unwrap();
        assert_eq!(names(&local), ["Recovered"]);
        assert_eq!(sync.pause_reason(&local), None);
        local.preferences.show_weekends = true;
        let (saved, _) = sync.save(&dir, &local, &stamp).unwrap();
        assert_eq!(
            fs::read_to_string(&remote).unwrap(),
            export_json(&saved, false)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn enabling_folder_sync_after_launch_checks_the_destination_before_writing() {
        let dir = temp_dir("enable-sync");
        let folder = dir.join("sync");
        fs::create_dir(&folder).unwrap();
        let remote = folder.join("user.json");
        let rejected = r#"{"version":2,"degreePlans":[]}"#;
        fs::write(&remote, rejected).unwrap();
        let mut local = UserData::default();
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        let mut sync = FolderSync::default();
        sync.pull(&dir, &mut local).unwrap();
        local.preferences.folder_sync_enabled = true;
        sync.save(&dir, &local, &FileStamp::empty()).unwrap();
        assert!(
            load_user_checked(&dir)
                .unwrap()
                .preferences
                .folder_sync_enabled
        );
        assert_eq!(fs::read_to_string(remote).unwrap(), rejected);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_copy_rejected_while_the_app_is_open_is_left_intact() {
        let dir = temp_dir("replaced-mid-session");
        let folder = dir.join("sync");
        let remote = folder.join("user.json");
        let mut local = UserData::default();
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        let mut sync = FolderSync::default();
        sync.pull(&dir, &mut local).unwrap();
        let (mut local, stamp) = sync.save(&dir, &local, &FileStamp::empty()).unwrap();
        assert!(remote.exists());
        assert_eq!(sync.take_notice(), None);

        // A newer client replaces the copy after it has already passed a check.
        let rejected = r#"{"version":2,"degreePlans":[]}"#;
        fs::write(&remote, rejected).unwrap();
        local.preferences.include_student_in_export = true;
        let (mut local, stamp) = sync.save(&dir, &local, &stamp).unwrap();
        assert_eq!(fs::read_to_string(&remote).unwrap(), rejected);
        assert_eq!(load_user_checked(&dir).unwrap(), local);
        assert!(sync.take_notice().unwrap().contains("newer version"));
        assert!(sync.pause_reason(&local).unwrap().contains("newer version"));

        // The pause holds and is reported once.
        local.preferences.show_weekends = true;
        let (local, _) = sync.save(&dir, &local, &stamp).unwrap();
        assert_eq!(load_user_checked(&dir).unwrap(), local);
        assert_eq!(fs::read_to_string(&remote).unwrap(), rejected);
        assert_eq!(sync.take_notice(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_supported_file_versions_reach_item_recovery() {
        use crate::model::USER_FILE_VERSION;

        for text in [
            r#"{"degreePlans":[{"name":"Original"}]}"#,
            r#"{"version":1,"degreePlans":[{"name":"Original"}]}"#,
        ] {
            let data = import_json(text).unwrap();
            assert_eq!(data.version, USER_FILE_VERSION);
            assert_eq!(names(&data), ["Original"]);
        }
        for version in ["-4294967294", "4294967297", "1.0", "null"] {
            let text = format!(r#"{{"version":{version},"degreePlans":[{{"name":"Broken"}}]}}"#);
            assert!(import_json(&text).is_err());
            assert_eq!(UserData::from_json_lossy(&text), UserData::default());
        }
    }

    #[test]
    fn settings_alone_are_readable_locally_but_cannot_replace_a_snapshot() {
        let dir = temp_dir("settings-only");
        let settings = r#"{"preferences":{"showWeekends":true}}"#;
        fs::write(dir.join("user.json"), settings).unwrap();
        let local = load_user_checked(&dir).unwrap();
        assert!(local.preferences.show_weekends);
        assert!(import_json(settings).is_err());
        assert!(import_folder_json(settings, &local).is_err());
        assert_eq!(
            import_json(&export_json(&UserData::default(), false)).unwrap(),
            UserData::default()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn external_imports_require_readable_items_in_each_nonempty_list() {
        let local = UserData::default();
        let invalid = r#"{"degreePlans":[null],"searchHistory":["CS"]}"#;
        for error in [
            import_json(invalid).unwrap_err(),
            import_folder_json(invalid, &local).unwrap_err(),
        ] {
            assert!(error.contains("degreePlans"), "{error}");
        }
        let mixed = r#"{"degreePlans":[],"searchHistory":[null,"CS"]}"#;
        for data in [
            import_json(mixed).unwrap(),
            import_folder_json(mixed, &local).unwrap(),
        ] {
            assert!(data.degree_plans.is_empty());
            assert_eq!(data.search_history, ["CS"]);
        }
    }

    #[test]
    fn windows_export_restores_every_list_and_degree_plan_change() {
        use crate::model::{
            CourseKey, CourseNumberLimit, RequirementReplacement, SubstitutionChange,
        };

        let dir = temp_dir("windows-export");
        let folder = dir.join("sync");
        fs::create_dir(&folder).unwrap();
        let remote = folder.join("user.json");
        let mut local = UserData::from_json_lossy(
            r#"{
                "saved":[{"termCode":"202710","key":{"subject":"CS","number":"3500"},"savedAt":1}],
                "recents":[{"termCode":"202710","key":{"subject":"CS","number":"3500"},"viewedAt":2}],
                "watchlist":[{"termCode":"202710","crn":"11111","courseKey":{"subject":"CS","number":"3500"},"addedAt":3}],
                "searchHistory":["old"]
            }"#,
        );
        local.create_plan("Old schedule", "202710");
        let mine = DegreePlan {
            id: "CCCCCCCC-0000-4000-8000-000000000001".parse().unwrap(),
            student_id: Some("local-id".into()),
            ..degree("Old degree")
        };
        local.add_degree_plan(mine);
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        let (mut local, stamp) = save_merging(&dir, &local, &FileStamp::empty()).unwrap();
        fs::write(
            &remote,
            r#"{
                "version":1,
                "saved":[{"termCode":"202710","key":{"subject":"CS","number":"2500"},"savedAt":"2026-01-01T00:00:01Z"}],
                "recents":[{"termCode":"202710","key":{"subject":"CS","number":"2500"},"viewedAt":"2026-01-01T00:00:02.25Z"}],
                "plans":[{
                    "id":"AAAAAAAA-0000-4000-8000-000000000001","name":"Fall","termCode":"202710",
                    "courses":[{"rowId":"BBBBBBBB-0000-4000-8000-000000000002","key":{"subject":"CS","number":"2500"}}],
                    "selectedCRNs":["22222"],"filters":{"freeDays":0},"isPrimary":true,
                    "createdAt":"2026-01-01T00:00:03Z","updatedAt":"2026-01-01T00:00:04.1234567Z"
                }],
                "watchlist":[{
                    "termCode":"202710","crn":"22222","courseKey":{"subject":"CS","number":"2500"},
                    "addedAt":"2026-01-01T00:00:05Z","lastCheckedAt":"2026-01-01T00:00:06.5Z",
                    "lastNotifiedAt":"2026-01-01T00:00:07Z",
                    "lastSeatsRemaining":4,"lastWaitlistRemaining":10,"lastWaitlistCount":0
                },{
                    "termCode":"202710","crn":"33333","courseKey":{"subject":"CS","number":"3500"},
                    "addedAt":"2026-01-01T00:00:05Z",
                    "lastSeatsRemaining":3,"lastWaitlistRemaining":8,"lastWaitlistCount":2
                }],
                "searchHistory":["CS"],
                "degreePlans":[{
                    "id":"CCCCCCCC-0000-4000-8000-000000000001","revision":2,"name":"Main",
                    "studentName":"Sample Person","studentID":"windows-id","concentrationID":"systems",
                    "completed":[{
                        "id":"DDDDDDDD-0000-4000-8000-000000000001","key":{"subject":"CS","number":"2500"},
                        "label":"CS 2500","title":"Fundamentals","credits":4,"selectedCrn":"22222"
                    }],
                    "terms":[{
                        "id":"DDDDDDDD-0000-4000-8000-000000000002","season":"fall","year":2026,
                        "courses":[{
                            "id":"DDDDDDDD-0000-4000-8000-000000000003","key":{"subject":"CS","number":"3500"},
                            "label":"CS 3500","title":"Design","credits":4,"selectedCrn":"33333"
                        }]
                    }],
                    "isPrimary":true,"createdAt":"2026-01-01T00:00:08Z","updatedAt":"2026-01-01T00:00:09Z",
                    "substitutions":[{
                        "id":"EEEEEEEE-0000-4000-8000-000000000001","ruleID":"r1","ruleTitle":"Core",
                        "change":{"countCourse":{"_0":{"subject":"CS","number":"2500"},"row":"dddddddd-0000-4000-8000-000000000001"}},
                        "note":"","createdAt":"2026-01-01T00:00:08Z"
                    },{
                        "id":"EEEEEEEE-0000-4000-8000-000000000002","ruleID":"r2","ruleTitle":"Electives",
                        "change":{"replace":{"_0":{
                            "count":2,"hours":8,"likeRuleID":"r1","likeRuleTitle":"Core",
                            "courses":[{"subject":"DS","number":"3000"}],"courseNumbers":{"atLeast":{"_0":3000}}
                        }}},
                        "note":"","createdAt":"2026-01-01T00:00:08Z"
                    }],
                    "courseEquivalences":[]
                },{
                    "id":"CCCCCCCC-0000-4000-8000-000000000002","revision":1,"name":"Alternate",
                    "completed":[],"terms":[],"isPrimary":false,
                    "createdAt":"2026-01-01T00:00:08Z","updatedAt":"2026-01-01T00:00:09Z",
                    "substitutions":[{
                        "id":"EEEEEEEE-0000-4000-8000-000000000003","ruleID":"r1","ruleTitle":"Core",
                        "change":{"waive":{}},"note":"Approved","createdAt":"2026-01-01T00:00:08Z"
                    },{
                        "id":"EEEEEEEE-0000-4000-8000-000000000004","ruleID":"r2","ruleTitle":"Electives",
                        "change":{"replace":{"_0":{"hours":4,"courses":[],"courseNumbers":{"anyNumber":{}}}}},
                        "note":"","createdAt":"2026-01-01T00:00:08Z"
                    },{
                        "id":"EEEEEEEE-0000-4000-8000-000000000005","ruleID":"r3","ruleTitle":"Capstone",
                        "change":{"replace":{"_0":{"count":1,"courses":[],"courseNumbers":{"sameAsRequirement":{}}}}},
                        "note":"","createdAt":"2026-01-01T00:00:08Z"
                    },{
                        "id":"EEEEEEEE-0000-4000-8000-000000000006","ruleID":"r4","ruleTitle":"Seminar",
                        "change":{"countCourse":{"_0":{"subject":"CS","number":"1210"}}},
                        "note":"","createdAt":"2026-01-01T00:00:08Z"
                    }],
                    "courseEquivalences":[]
                }],
                "dismissedEquivalences":[]
            }"#,
        )
        .unwrap();
        set_mtime(&remote, stamp.mtime.unwrap() + Duration::from_secs(60));
        let check = |data: &UserData| {
            assert_eq!(data.search_history, ["CS"]);
            assert_eq!(data.saved.len(), 1);
            assert_eq!(data.saved[0].key.number, "2500");
            assert_eq!(data.saved[0].saved_at, 1_767_225_601.0);
            assert_eq!(data.recents[0].viewed_at, 1_767_225_602.25);
            let plan = &data.plans[0];
            assert_eq!(plan.name, "Fall");
            assert_eq!(
                plan.courses[0].id.to_string(),
                "bbbbbbbb-0000-4000-8000-000000000002"
            );
            assert_eq!(plan.selected_crns, ["22222"]);
            assert_eq!(plan.created_at, 1_767_225_603.0);
            assert_eq!(plan.updated_at, 1_767_225_604.123_456_7);
            let watch = &data.watchlist[0];
            assert_eq!(watch.crn, "22222");
            assert_eq!(watch.added_at, 1_767_225_605.0);
            assert_eq!(watch.last_checked_at, Some(1_767_225_606.5));
            assert_eq!(watch.last_notified_at, Some(1_767_225_607.0));
            assert_eq!(watch.last_seats_remaining, 4);
            // Seats held for a waitlist are not open, so clearing it must alert.
            assert_eq!(data.watchlist[1].last_seats_remaining, 0);
            assert_eq!(data.watchlist[1].last_waitlist_remaining, 8);

            assert_eq!(names(data), ["Main", "Alternate"]);
            let main = &data.degree_plans[0];
            assert_eq!(main.concentration_id.as_deref(), Some("systems"));
            assert_eq!(main.completed[0].crn.as_deref(), Some("22222"));
            assert_eq!(main.terms[0].courses[0].crn.as_deref(), Some("33333"));
            let key = |subject: &str, number: &str| CourseKey {
                subject: subject.into(),
                number: number.into(),
            };
            let replace = |count, hours, course_numbers| RequirementReplacement {
                count,
                hours,
                like_rule_id: None,
                like_rule_title: None,
                courses: vec![],
                course_numbers: Some(course_numbers),
            };
            let changes = |plan: &DegreePlan| -> Vec<SubstitutionChange> {
                plan.substitutions
                    .iter()
                    .map(|item| item.change.clone())
                    .collect()
            };
            assert_eq!(
                changes(main),
                [
                    SubstitutionChange::count_row(key("CS", "2500"), main.completed[0].id),
                    SubstitutionChange::Replace(RequirementReplacement {
                        like_rule_id: Some("r1".into()),
                        like_rule_title: Some("Core".into()),
                        courses: vec![key("DS", "3000")],
                        ..replace(Some(2), Some(8.0), CourseNumberLimit::AtLeast(3000))
                    }),
                ]
            );
            assert_eq!(
                changes(&data.degree_plans[1]),
                [
                    SubstitutionChange::Waive,
                    SubstitutionChange::Replace(replace(
                        None,
                        Some(4.0),
                        CourseNumberLimit::AnyNumber
                    )),
                    SubstitutionChange::Replace(replace(
                        Some(1),
                        None,
                        CourseNumberLimit::SameAsRequirement
                    )),
                    SubstitutionChange::count_course(key("CS", "1210")),
                ]
            );
        };
        let restore_dir = dir.join("restore");
        let (_, restore_stamp) = save_merging(&restore_dir, &local, &FileStamp::empty()).unwrap();
        let original = fs::read(restore_dir.join("user.json")).unwrap();
        let (restored, _) = restore_backup(&restore_dir, &remote, &restore_stamp).unwrap();
        check(&restored);
        assert_eq!(
            restored.degree_plans[0].student_id.as_deref(),
            Some("windows-id")
        );
        assert!(!restored.preferences.folder_sync_enabled);
        assert_eq!(
            fs::read(restore_dir.join("user.json.bak")).unwrap(),
            original
        );
        assert_eq!(load_user_checked(&restore_dir).unwrap(), restored);

        let mut sync = FolderSync::default();
        sync.pull(&dir, &mut local).unwrap();
        check(&local);
        assert_eq!(
            local.degree_plans[0].student_id.as_deref(),
            Some("local-id")
        );
        assert!(local.preferences.folder_sync_enabled);
        local.preferences.show_weekends = true;
        sync.save(&dir, &local, &stamp).unwrap();
        let shared = fs::read_to_string(&remote).unwrap();
        for private in ["studentI", "studentName", "windows-id", "local-id"] {
            assert!(!shared.contains(private), "{private}");
        }
        // Linux keeps writing its own field names and shapes.
        let written: serde_json::Value = serde_json::from_str(&shared).unwrap();
        let plans = &written["degreePlans"];
        assert_eq!(plans[0]["concentrationId"], "systems");
        assert_eq!(plans[0]["completed"][0]["crn"], "22222");
        assert_eq!(
            plans[0]["substitutions"][0]["change"]["countCourse"]["subject"],
            "CS"
        );
        assert_eq!(plans[1]["substitutions"][0]["change"], "waive");
        let reloaded = import_json(&shared).unwrap();
        assert!(reloaded.preferences.show_weekends);
        check(&reloaded);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn valid_imports_still_recover_readable_items() {
        let dir = temp_dir("recover-items");
        let folder = dir.join("sync");
        fs::create_dir(&folder).unwrap();
        let remote = folder.join("user.json");
        fs::write(
            &remote,
            r#"{"degreePlans":[null,{"name":"Recovered"},{"id":"bad"}]}"#,
        )
        .unwrap();
        let mut local = UserData::default();
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(folder.display().to_string());
        FolderSync::default().pull(&dir, &mut local).unwrap();
        assert_eq!(names(&local), ["Recovered"]);
        assert!(local.preferences.folder_sync_enabled);
        let (restored, stamp) = restore_backup(&dir, &remote, &FileStamp::empty()).unwrap();
        assert_eq!(names(&restored), ["Recovered"]);
        assert!(!restored.preferences.folder_sync_enabled);
        assert_eq!(restored, stamp.baseline);
        assert_eq!(restored, load_user_checked(&dir).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    fn names(data: &UserData) -> Vec<String> {
        data.degree_plans
            .iter()
            .map(|plan| plan.name.clone())
            .collect()
    }

    #[test]
    fn local_plan_names_survive_create_reload_and_resave() {
        let dir = temp_dir("local-headers");
        let name = "Transfer Student: Spring 2027";
        let (created, revision) = crate::planfile::create_plan(&dir, name, vec![]).unwrap();
        assert_eq!(created.name, name);
        let (mut data, stamp) = load_stamped(&dir);
        assert_eq!(data.degree_plans[0], created);
        data.preferences.show_weekends = true;
        save_merging(&dir, &data, &stamp).unwrap();
        let saved = load_user_checked(&dir).unwrap();
        assert_eq!(saved.degree_plans[0], created);
        assert_eq!(plan_revision(&saved, created.id), revision);

        data.degree_plans[0].program = Some("Visiting Student: Spring 2027".into());
        let shared = export_json(&data, false);
        let pulled = import_folder_json(&shared, &data).unwrap();
        assert_eq!(pulled.degree_plans, data.degree_plans);
        let other = import_folder_json(&shared, &UserData::default()).unwrap();
        assert_eq!(other.degree_plans[0].name, "Transfer");
        assert_eq!(other.degree_plans[0].program.as_deref(), Some("Visiting"));

        // A user can also rename a PDF plan. A lone label is ambiguous.
        for source in [None, Some("plan.pdf".to_string())] {
            data.degree_plans[0].imported_from = source;
            let restored = import_json(&export_json(&data, true)).unwrap();
            let plan = &restored.degree_plans[0];
            assert_eq!(crate::degree_format::export_name(plan, true), name);
            assert_eq!(crate::degree_format::export_name(plan, false), "Transfer");
            for output in redacted_outputs(&restored) {
                assert!(output.contains("Transfer"));
                assert!(!output.contains("Spring 2027"));
            }
            assert_eq!(restored.degree_plans[0].name, name);
        }
        fs::remove_dir_all(dir).unwrap();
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
