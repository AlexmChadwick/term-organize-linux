//! A `user.json` that drops anything on decode must not become a write baseline.

use serde_json::json;
use termorganize_core::model::{DegreePlan, UserData};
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

#[test]
fn schedule_preferences_and_plan_revisions_that_fail_to_decode_are_refused() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let mut local = UserData::default();
    local.create_plan("Fall Plan", "202710");
    let valid_block = json!({
        "label": "Work",
        "days": 2,
        "start": 600,
        "end": 700,
        "strength": "required",
        "isEnabled": true,
    });
    let invalid_block = json!({
        "label": "Club",
        "days": 4,
        "start": 900,
        "end": 1000,
        "strength": "bogus",
    });

    for bad_prefs in [
        json!("text"),
        json!([]),
        json!(7),
        json!({"blockedTimes": [valid_block.clone(), invalid_block]}),
        json!({"blockedTimes": [[]]}),
        json!({"blockedTimes": "nope"}),
        json!({"blockedTimes": null}),
        json!({"timeOfDay": {"morning": "bogus"}}),
        json!({"timeOfDay": {"bogus": "prefer"}}),
        json!({"timeOfDay": 7}),
        json!({"timeOfDay": null}),
        json!({"daysOff": null}),
        json!({"daysOffStrength": "maybe"}),
        json!({"dayLayout": "diagonal"}),
        json!({"maxClassesPerDay": "two"}),
        json!({"maxMinutesPerDay": "many"}),
        json!({"gaps": "wide"}),
        json!({"breaks": "long"}),
        json!({"minimumBreakMinutes": "ten"}),
        json!({"minimumBreakStrength": "maybe"}),
        json!({"lunch": {"start": "bad"}}),
        json!({"lunch": []}),
        json!({"earliestStart": {"minutes": 540, "strength": "bogus"}}),
        json!({"earliestStart": [540]}),
        json!({"latestEnd": "late"}),
        json!({"format": "hybridish"}),
        json!({"formatStrength": "maybe"}),
        json!({"campus": 3}),
        json!({"campusStrength": "maybe"}),
        json!({"seats": "maybe"}),
        json!({"preferredInstructors": [1]}),
        json!({"avoidedInstructors": "someone"}),
        json!({"creditTarget": {"lower": "bad", "upper": 16}}),
        json!({"creditTarget": [12, 16]}),
    ] {
        let mut file: serde_json::Value =
            serde_json::from_str(&store::export_json(&local)).unwrap();
        file["plans"][0]["preferences"] = bad_prefs.clone();
        let bytes = serde_json::to_vec(&file).unwrap();
        std::fs::write(dir.join("user.json"), &bytes).unwrap();

        let err = match store::read_folder_copy(&dir, &local) {
            Err(err) => err,
            Ok(other) => panic!("expected read_folder_copy error for {bad_prefs}, got {other:?}"),
        };
        assert_eq!(err, "user.json has invalid plans", "{bad_prefs}");
        assert_eq!(
            store::load_user_checked(&dir).unwrap_err(),
            "user.json has invalid plans",
            "{bad_prefs}"
        );
        assert!(store::save_user(&dir, &local).is_err(), "{bad_prefs}");
        let (readable, _, err) = store::load_readable(&dir);
        assert_eq!(err.as_deref(), Some("user.json has invalid plans"));
        assert_eq!(readable.plans.len(), 1);
        assert_eq!(std::fs::read(dir.join("user.json")).unwrap(), bytes);
    }

    // The QA case keeps the valid blocked time visible in read-only mode.
    let mut qa_file: serde_json::Value = serde_json::from_str(&store::export_json(&local)).unwrap();
    qa_file["plans"][0]["preferences"] = json!({
        "blockedTimes": [valid_block.clone(), {
            "label": "Club",
            "days": 4,
            "start": 900,
            "end": 1000,
            "strength": "bogus",
        }]
    });
    std::fs::write(dir.join("user.json"), serde_json::to_vec(&qa_file).unwrap()).unwrap();
    let (readable, _, err) = store::load_readable(&dir);
    assert_eq!(err.as_deref(), Some("user.json has invalid plans"));
    assert_eq!(
        readable.plans[0]
            .preferences
            .as_ref()
            .map(|p| p.blocked_times.len()),
        Some(1)
    );

    // Nullable optionals, null preferences, valid nested fields and unknown keys stay accepted.
    for ok_prefs in [
        serde_json::Value::Null,
        json!({
            "earliestStart": null,
            "latestEnd": null,
            "maxClassesPerDay": null,
            "maxMinutesPerDay": null,
            "lunch": null,
            "campus": null,
            "creditTarget": null,
            "timeOfDay": {"morning": "prefer"},
            "blockedTimes": [valid_block],
            "futureField": 1,
        }),
    ] {
        let mut file: serde_json::Value =
            serde_json::from_str(&store::export_json(&local)).unwrap();
        file["plans"][0]["preferences"] = ok_prefs.clone();
        std::fs::write(dir.join("user.json"), serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(store::read_folder_copy(&dir, &local).is_ok(), "{ok_prefs}");
        assert!(store::load_user_checked(&dir).is_ok(), "{ok_prefs}");
    }

    // Invalid planRevisions values are refused instead of resetting to revision 1.
    for bad_revisions in [
        json!([]),
        json!({"plan-a": -1}),
        json!({"plan-a": "2"}),
        json!({"plan-a": 1.5}),
        json!({"plan-a": null}),
    ] {
        let mut file: serde_json::Value =
            serde_json::from_str(&store::export_json(&local)).unwrap();
        file["planRevisions"] = bad_revisions.clone();
        let bytes = serde_json::to_vec(&file).unwrap();
        std::fs::write(dir.join("user.json"), &bytes).unwrap();

        assert_eq!(
            store::read_folder_copy(&dir, &local).unwrap_err(),
            "user.json has invalid planRevisions",
            "{bad_revisions}"
        );
        assert_eq!(
            store::load_user_checked(&dir).unwrap_err(),
            "user.json has invalid planRevisions",
            "{bad_revisions}"
        );
        assert!(store::save_user(&dir, &local).is_err(), "{bad_revisions}");
        assert_eq!(std::fs::read(dir.join("user.json")).unwrap(), bytes);
    }

    // Zero and positive integer revisions remain valid.
    for ok_revisions in [json!({}), json!({"plan-a": 0, "plan-b": 2})] {
        let mut file: serde_json::Value =
            serde_json::from_str(&store::export_json(&local)).unwrap();
        file["planRevisions"] = ok_revisions.clone();
        std::fs::write(dir.join("user.json"), serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(
            store::read_folder_copy(&dir, &local).is_ok(),
            "{ok_revisions}"
        );
        assert!(store::load_user_checked(&dir).is_ok(), "{ok_revisions}");
    }

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn course_equivalences_that_are_not_a_list_are_refused() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let local = UserData {
        degree_plans: vec![DegreePlan {
            name: "My Plan".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let with_equivalences = |value: &serde_json::Value| {
        let mut file: serde_json::Value =
            serde_json::from_str(&store::export_json(&local)).unwrap();
        file["degreePlans"][0]["courseEquivalences"] = value.clone();
        serde_json::to_vec(&file).unwrap()
    };

    for bad in [
        json!("text"),
        json!(7),
        json!(-7),
        json!(1.5),
        json!(true),
        json!({"items": []}),
    ] {
        let bytes = with_equivalences(&bad);
        std::fs::write(dir.join("user.json"), &bytes).unwrap();

        let expected = "user.json has invalid degreePlans";
        assert_eq!(
            store::read_folder_copy(&dir, &local).err().as_deref(),
            Some(expected),
            "{bad}"
        );
        assert_eq!(
            store::load_user_checked(&dir).err().as_deref(),
            Some(expected),
            "{bad}"
        );
        assert!(store::save_user(&dir, &local).is_err(), "{bad}");
        // Read-only display still shows the plan.
        let (readable, _, err) = store::load_readable(&dir);
        assert_eq!(err.as_deref(), Some(expected), "{bad}");
        assert_eq!(readable.degree_plans[0].name, "My Plan", "{bad}");
        assert_eq!(std::fs::read(dir.join("user.json")).unwrap(), bytes);
    }

    // Null holds nothing to lose, and plans saved before the field existed omit it.
    for ok in [json!(null), json!([])] {
        std::fs::write(dir.join("user.json"), with_equivalences(&ok)).unwrap();
        assert!(store::read_folder_copy(&dir, &local).is_ok(), "{ok}");
        assert!(store::load_user_checked(&dir).is_ok(), "{ok}");
    }
    let mut file: serde_json::Value = serde_json::from_str(&store::export_json(&local)).unwrap();
    file["degreePlans"][0]
        .as_object_mut()
        .unwrap()
        .remove("courseEquivalences");
    std::fs::write(dir.join("user.json"), serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(store::load_user_checked(&dir).is_ok());

    std::fs::remove_dir_all(dir).unwrap();
}
