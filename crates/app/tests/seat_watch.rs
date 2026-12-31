use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use uuid::Uuid;

fn seat_watch(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_termorganize"))
        .arg("--seat-watch")
        .env("TERMORGANIZE_DATA", dir)
        .output()
        .unwrap()
}

fn assert_load_error(dir: &Path, reason: &str) {
    let output = seat_watch(dir);
    assert_eq!(output.status.code(), Some(1));
    for stream in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(!text.contains("private-timer-data"));
        assert!(!text.contains(dir.to_str().unwrap()));
    }
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("could not load watchlist"), "{error}");
    assert!(error.contains("user.json"), "{error}");
    assert!(error.contains(reason), "{error}");
}

#[test]
fn timer_reports_failed_loads_without_claiming_an_empty_watchlist() {
    let dir = std::env::temp_dir().join(format!("private-timer-data-{}", Uuid::new_v4()));
    let path = dir.join("user.json");
    // A directory cannot be read as a file even when the test runs as root.
    fs::create_dir_all(&path).unwrap();
    assert_load_error(&dir, "could not be read");
    fs::remove_dir(&path).unwrap();
    for (text, reason) in [
        ("{", "malformed JSON"),
        ("[]", "expected an object"),
        (r#"{"version":999}"#, "unknown newer version"),
        (r#"{"plans":[{"id":"bad"}]}"#, "invalid plans"),
        (r#"{"degreePlans":[{"id":"bad"}]}"#, "invalid degreePlans"),
        (r#"{"watchlist":{}}"#, "invalid watchlist"),
        (r#"{"watchlist":[{}]}"#, "invalid watchlist"),
    ] {
        fs::write(&path, text).unwrap();
        assert_load_error(&dir, reason);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn timer_accepts_a_missing_file_or_valid_empty_watchlist() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    for text in [None, Some("{}"), Some(r#"{"watchlist":[]}"#)] {
        if let Some(text) = text {
            fs::write(dir.join("user.json"), text).unwrap();
        }
        let output = seat_watch(&dir);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout, b"ok\t0 watched\n");
    }
    fs::remove_dir_all(dir).unwrap();
}
