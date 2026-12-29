//! Runs in its own process because it sets the variables that choose the data directory.

use std::fs;
use std::time::{Duration, SystemTime};
use termorganize_core::store;

#[test]
fn the_data_directory_does_not_follow_a_newer_copy_after_launch() {
    let home = std::env::temp_dir().join(format!("termorganize-binding-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let native = store::native_data_dir(Some(&home), None);
    let flatpak = store::flatpak_data_dir(&home);
    for (dir, seconds) in [(&native, 10), (&flatpak, 20)] {
        fs::create_dir_all(dir).unwrap();
        let file = fs::File::create(dir.join("user.json")).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
        if dir == &native {
            std::env::remove_var("TERMORGANIZE_DATA");
            std::env::remove_var("XDG_DATA_HOME");
            std::env::set_var("HOME", &home);
            assert_eq!(store::data_dir(), native);
        }
    }
    assert_eq!(store::resolve_data_dir(Some(&home), None), flatpak);
    assert_eq!(store::data_dir(), native);
    assert_eq!(store::user_path(), native.join("user.json"));
    fs::remove_dir_all(home).unwrap();
}
