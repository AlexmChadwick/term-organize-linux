use super::*;

#[test]
fn description_limit_counts_trimmed_graphemes() {
    assert!(matches!(interpret(" \n\t"), Err(InterpretError::Empty)));
    assert!(matches!(
        interpret("hello"),
        Err(InterpretError::NothingFound)
    ));
    let text = format!("lunch {}", "e\u{301}".repeat(MAX_DESCRIPTION - 6));
    assert!(interpret(&format!(" {text}\n")).is_ok());
    assert!(matches!(
        interpret(&format!("{text}!")),
        Err(InterpretError::TooLong)
    ));
}

#[test]
fn clock_forms_and_boundaries() {
    for (text, minutes) in [
        ("12 a.m.", 0),
        ("NOON", 720),
        ("12 PM", 720),
        ("6:30 p.m.", 1110),
        ("930", 570),
        ("+930", 570),
        ("1800", 1080),
        ("23:59", 1439),
        ("24:00", 1440),
        ("midnight", 1440),
    ] {
        assert_eq!(minutes_from_clock(text), Some(minutes), "{text}");
    }
    for text in [
        "", "am", "0pm", "13am", "9:", ":30", "9:60", "24:01", "2500", "9:30:10",
    ] {
        assert_eq!(minutes_from_clock(text), None, "{text}");
    }
}

#[test]
fn grounding_respects_soft_limits_and_unicode_numbers() {
    let draft = PreferencesDraft {
        max_hours_per_day: Some(4),
        ..Default::default()
    };
    let soft = draft.grounded("If it's possible no classes before 10, ４ hours a day");
    assert_eq!(soft.time_limits_flexible, Some(true));
    assert_eq!(soft.max_hours_per_day, Some(4));
    let firm = draft.grounded("If it's possible no classes before 10 but I must finish by noon");
    assert_eq!(firm.time_limits_flexible, Some(false));
    assert_eq!(firm.max_hours_per_day, None);
}

#[test]
fn repeated_commitments_match_unicode_labels_case_insensitively() {
    let block = DraftBlock {
        label: "Café".into(),
        days: vec![DraftWeekday::Sunday],
        start: "18:00".into(),
        end: "8".into(),
    };
    let draft = PreferencesDraft {
        blocked_times: Some(vec![
            block.clone(),
            DraftBlock {
                label: " CAFÉ ".into(),
                ..block
            },
        ]),
        ..Default::default()
    };
    let p = draft.applied(&SchedulePreferences::default());
    assert_eq!(p.blocked_times.len(), 1);
    assert_eq!(p.blocked_times[0].end, 1200);
}
