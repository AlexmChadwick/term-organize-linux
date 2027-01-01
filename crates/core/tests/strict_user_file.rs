//! A `user.json` that drops anything on decode must not become a write baseline.

use serde_json::json;
use termorganize_core::model::UserData;
use termorganize_core::store;

#[test]
fn a_record_or_preferences_that_fail_to_decode_are_refused() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let local = UserData::default();
    let no_term = json!([{"key": {"subject": "CS", "number": "3000"}}]);
    for (field, bad) in [
        ("saved", no_term.clone()),
        ("recents", no_term),
        ("searchHistory", json!([1])),
        ("dismissedEquivalences", json!([1])),
        ("preferences", json!({"showWeekends": "yes"})),
        ("preferences", json!([])),
        ("preferences", json!("text")),
    ] {
        let mut file: serde_json::Value =
            serde_json::from_str(&store::export_json(&local)).unwrap();
        file[field] = bad.clone();
        let bytes = serde_json::to_vec(&file).unwrap();
        std::fs::write(dir.join("user.json"), &bytes).unwrap();

        let expected = format!("user.json has invalid {field}");
        assert_eq!(
            store::read_folder_copy(&dir, &local).unwrap_err(),
            expected,
            "{bad}"
        );
        assert_eq!(store::load_user_checked(&dir).unwrap_err(), expected);
        assert!(store::save_user(&dir, &local).is_err());
        assert_eq!(std::fs::read(dir.join("user.json")).unwrap(), bytes);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
