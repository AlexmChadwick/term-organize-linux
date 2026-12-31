//! Leave a rejected sync copy alone for the rest of this session, even if a
//! transfer finishes while the app is open. Other folders can still be used.
use super::*;
use std::io;
use std::path::Path;
use std::time::SystemTime;

pub(super) const PAUSED: &str =
    "Folder sync paused. Fix or move user.json in the sync folder, then restart Term Organize.";

#[derive(Default)]
pub(super) struct FolderSync {
    paused: HashSet<PathBuf>,
}

fn folder(data: &UserData) -> Option<&Path> {
    let prefs = &data.preferences;
    if !prefs.folder_sync_enabled {
        return None;
    }
    prefs.folder_sync_path.as_deref().map(Path::new)
}

fn read_copy(dir: &Path, local: &UserData) -> io::Result<Option<(UserData, SystemTime)>> {
    let file = match std::fs::File::open(dir.join("user.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let modified = file.metadata()?.modified()?;
    let text = io::read_to_string(file)?;
    let imported = store::import_folder_json(&text, local).ok_or(io::ErrorKind::InvalidData)?;
    Ok(Some((imported, modified)))
}

impl FolderSync {
    pub(super) fn pull(&mut self, data: &mut UserData, local_time: Option<SystemTime>) {
        let Some(dir) = folder(data) else { return };
        // A local save during an earlier pause can make an invalid copy look
        // older. Validate before comparing timestamps, even after a restart.
        let (mut imported, modified) = match read_copy(dir, data) {
            Ok(Some(copy)) => copy,
            Ok(None) => return,
            Err(_) => {
                self.paused.insert(dir.to_owned());
                return;
            }
        };
        if store::should_pull_folder(Some(modified), local_time) {
            imported
                .preferences
                .color_scheme
                .clone_from(&data.preferences.color_scheme);
            imported.preferences.seat_check_minutes = data.preferences.seat_check_minutes;
            *data = imported;
        }
    }

    pub(super) fn is_paused(&self, data: &UserData) -> bool {
        folder(data).is_some_and(|dir| self.paused.contains(dir))
    }

    pub(super) fn push(&mut self, data: &UserData) -> Result<(), &'static str> {
        let Some(dir) = folder(data) else {
            return Ok(());
        };
        if self.paused.contains(dir) {
            return Ok(());
        }
        // The path or the file may have changed since startup.
        if read_copy(dir, data).is_err() {
            self.paused.insert(dir.to_owned());
            return Err(PAUSED);
        }
        std::fs::create_dir_all(dir)
            .and_then(|_| std::fs::write(dir.join("user.json"), store::export_json(data, false)))
            .map_err(|_| "Saved locally. Could not write to the sync folder.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_copy_stays_protected_across_path_changes_and_restarts() {
        let root = std::env::temp_dir().join(format!("termorganize-{}", Uuid::new_v4()));
        let original = root.join("shared");
        let path = original.join("user.json");
        let mut local = UserData::default();
        local.create_plan("Local", "202710");
        local.preferences.folder_sync_enabled = true;
        local.preferences.folder_sync_path = Some(original.to_str().unwrap().into());
        local.preferences.color_scheme = Some("dark".into());
        local.preferences.seat_check_minutes = 45;
        let mut sync = FolderSync::default();
        sync.push(&local).unwrap();

        // An incomplete transfer starts while the app is open.
        let partial = r#"{"version":1,"plans":["#;
        std::fs::write(&path, partial).unwrap();
        assert_eq!(sync.push(&local), Err(PAUSED));
        let other = root.join("other");
        local.preferences.folder_sync_path = Some(other.to_str().unwrap().into());
        sync.push(&local).unwrap();
        assert!(other.join("user.json").is_file());
        local.preferences.folder_sync_path = Some(original.to_str().unwrap().into());
        sync.push(&local).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), partial);

        // A newer local timestamp does not make the damaged copy safe.
        let mut restarted = FolderSync::default();
        restarted.pull(
            &mut local,
            Some(SystemTime::now() + Duration::from_secs(60)),
        );
        assert!(restarted.is_paused(&local));
        let mut remote = UserData::default();
        remote.create_plan("Remote", "202710");
        let repaired = store::export_json(&remote, false);
        std::fs::write(&path, &repaired).unwrap();
        restarted.push(&local).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), repaired);

        let mut resumed = FolderSync::default();
        resumed.pull(&mut local, Some(SystemTime::UNIX_EPOCH));
        assert_eq!(local.plans, remote.plans);
        assert_eq!(local.preferences.color_scheme.as_deref(), Some("dark"));
        assert_eq!(local.preferences.seat_check_minutes, 45);
        assert_eq!(folder(&local), Some(original.as_path()));
        assert!(!resumed.is_paused(&local));
        local.create_plan("After repair", "202710");
        resumed.push(&local).unwrap();
        assert_eq!(
            store::load_user_checked(&original).unwrap().plans,
            local.plans
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
