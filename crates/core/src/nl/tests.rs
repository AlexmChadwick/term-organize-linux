use super::*;

mod reported;

fn existing_survey() -> SchedulePreferences {
    let mut survey = SchedulePreferences {
        earliest_start: Some(TimeLimit {
            minutes: 540,
            strength: PreferenceStrength::Preferred,
        }),
        latest_end: Some(TimeLimit {
            minutes: 1080,
            strength: PreferenceStrength::Preferred,
        }),
        days_off: DaySet::FRIDAY,
        max_classes_per_day: Some(4),
        max_minutes_per_day: Some(360),
        format: FormatPreference::Hybrid,
        seats: SeatPolicy::OpenOnly,
        blocked_times: vec![BlockedTime::new("Café", DaySet::SUNDAY, 1080, 1200)],
        ..Default::default()
    };
    survey.set_band(TimeBand::Midday, TimePreference::Prefer);
    survey.set_band(TimeBand::Night, TimePreference::Avoid);
    survey
}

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
        ("5:3", 303),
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

    let base = existing_survey();
    let draft = interpret("CAFE\u{301} Sundays 6-8pm").unwrap();
    assert_eq!(draft.applied(&base), base);
}

#[test]
fn swift_prompt_keeps_choir_separate_from_friday_off() {
    let draft = interpret("No classes before 10, choir Tuesdays 6-8pm, Fridays off").unwrap();
    assert_eq!(draft.earliest_start.as_deref(), Some("10:00"));
    assert_eq!(draft.days_off, Some(vec![DraftWeekday::Friday]));
    assert_eq!(draft.days_off_required, Some(false));
    assert_eq!(draft.filled_count(), 3);
    assert_eq!(
        draft.blocked_times,
        Some(vec![DraftBlock {
            // The Swift example uses "Choir". Linux preserves the typed label.
            label: "choir".into(),
            days: vec![DraftWeekday::Tuesday],
            start: "18:00".into(),
            end: "20:00".into(),
        }])
    );
}

#[test]
fn punctuation_keeps_the_commitment_local_to_its_day() {
    for (text, label) in [
        ("Work Tuesdays, 6pm-8pm, Fridays off", "Work"),
        (
            "Fridays off and ACM Club Tuesdays: from 6 to 8 PM",
            "ACM Club",
        ),
        ("Fridays off AND iOS Tuesdays,6-8pm", "iOS"),
    ] {
        let p = interpret(text)
            .unwrap()
            .applied(&SchedulePreferences::default());
        assert_eq!(p.days_off, DaySet::FRIDAY, "{text}");
        assert_eq!(p.blocked_times.len(), 1, "{text}");
        let block = &p.blocked_times[0];
        assert_eq!(block.label, label);
        assert_eq!(block.days, DaySet::TUESDAY);
        assert_eq!((block.start, block.end), (1080, 1200));
    }
}

#[test]
fn multi_day_commitments_keep_labels_and_hours() {
    let draft = interpret("I have robotics club Tuesdays and Thursdays 6\u{2013}8pm and work Sundays from 11 to 1 pm, I'd like Fridays off and a lunch break").unwrap();
    let p = draft.applied(&SchedulePreferences::default());
    assert_eq!(p.days_off, DaySet::FRIDAY);
    assert!(p.lunch.is_some());
    assert_eq!(p.blocked_times.len(), 2);
    let club = &p.blocked_times[0];
    assert_eq!(club.label, "robotics club");
    assert_eq!(club.days, DaySet::TUESDAY.union(DaySet::THURSDAY));
    assert_eq!((club.start, club.end), (1080, 1200));
    let work = &p.blocked_times[1];
    assert_eq!(work.label, "work");
    assert_eq!(work.days, DaySet::SUNDAY);
    assert_eq!((work.start, work.end), (660, 780));
}

#[test]
fn only_explicit_days_off_are_selected() {
    use DraftWeekday::*;
    for (text, days) in [
        (
            "No classes on Mondays and Wednesdays",
            vec![Monday, Wednesday],
        ),
        ("Tues, Thurs & Sat off", vec![Tuesday, Thursday, Saturday]),
        ("No Fridays", vec![Friday]),
        ("No classes before 10 and work Mondays 6am-8pm", vec![]),
        ("coffee Monday, lunch Tuesday", vec![]),
    ] {
        assert_eq!(
            interpret(text).unwrap().days_off.unwrap_or_default(),
            days,
            "{text}"
        );
    }
}

#[test]
fn weekday_limits_do_not_change_global_limits_or_days_off() {
    let base = existing_survey();
    for text in [
        "No classes on Mondays before 10",
        "Mondays: no classes before 10",
        "Tuesdays:nothing after 4pm",
        "No classes on Mondays and Wednesdays after 5pm",
        "On Tuesdays, nothing before 9",
        "No classes before 10 on Thursdays",
        "out by 5 a.m. on Monday",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    let draft = interpret("No classes on Mondays before 10, Fridays off and done by 5").unwrap();
    let p = draft.applied(&base);
    assert_eq!(p.earliest_start, base.earliest_start);
    assert_eq!(p.days_off, DaySet::FRIDAY);
    assert_eq!(p.days_off_strength, PreferenceStrength::Preferred);
    assert_eq!(p.latest_end.unwrap().minutes, 1020);
}

#[test]
fn weekday_introductions_keep_limits_local_and_leave_other_wishes_intact() {
    let base = existing_survey();
    for text in [
        "Mondays: I need to be done by 5",
        "On Tuesday, I have to be out by 4",
        "Mondays and Wednesdays I would like to finish by 5",
        "Friday: I'd like to start after 10",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.filled_count(), 1, "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }

    let mut expected = base.clone();
    expected.days_off = DaySet::MONDAY;
    expected.days_off_strength = PreferenceStrength::Required;
    for text in [
        "No classes on Monday, Tuesday: no classes before 10",
        "No classes on Monday and Tuesday I need to be done by 5",
        "No classes on Monday, Tuesday I need my last class to end by 5",
        "No classes on Monday, Tuesday nothing after 4pm",
        "No classes on Monday, Tuesday: before 10",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.filled_count(), 1, "{text}");
        assert_eq!(draft.applied(&base), expected, "{text}");
    }

    let draft = interpret("Mondays off and I need to be done by 5").unwrap();
    assert_eq!(draft.days_off, Some(vec![DraftWeekday::Monday]));
    assert_eq!(draft.latest_end.as_deref(), Some("17:00"));
}

#[test]
fn a_subject_inside_a_weekday_request_keeps_the_limit_local() {
    let base = existing_survey();
    let mut lunch_only = base.clone();
    lunch_only.lunch = Some(LunchBreak::default());
    for text in [
        "On Mondays, I need my classes to be done by 5",
        "Tuesdays: I'd like my last class to end by 4",
        "On Wednesdays I want all my lectures to start after 10",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, lunch")).unwrap();
        assert_eq!(draft.applied(&base), lunch_only, "{text}");
    }
    let draft = interpret("Mondays off and I need my classes to be done by 5").unwrap();
    assert_eq!(draft.days_off, Some(vec![DraftWeekday::Monday]));
    assert_eq!(draft.latest_end.as_deref(), Some("17:00"));
}

#[test]
fn a_weekday_limit_stops_before_a_separate_day_off() {
    let mut base = existing_survey();
    base.days_off = DaySet::SATURDAY;
    let mut expected = base.clone();
    expected.days_off = DaySet::FRIDAY;
    expected.days_off_strength = PreferenceStrength::Preferred;
    for text in [
        "No classes before 10 on Mondays and Fridays off",
        "No classes before 10 on Mondays, Wednesdays and Fridays off",
        "Mondays: no classes before 10, Fridays free",
        "Done by 5 on Tuesdays, Fridays off",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.days_off, Some(vec![DraftWeekday::Friday]), "{text}");
        assert_eq!(draft.filled_count(), 1, "{text}");
        assert_eq!(draft.applied(&base), expected, "{text}");
    }
}

#[test]
fn days_off_and_commitments_do_not_claim_the_same_weekday_list() {
    let base = existing_survey();
    for text in [
        "No classes on Monday, Tuesday 6-8pm",
        "No classes on Monday and Tuesday: from 6 to 8 PM",
        "No classes on Monday, Tuesday between 6pm and 8pm",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.days_off, Some(vec![DraftWeekday::Monday]), "{text}");
        let p = draft.applied(&base);
        assert_eq!(p.days_off, DaySet::MONDAY);
        assert_eq!(p.days_off_strength, PreferenceStrength::Required);
        assert_eq!(p.blocked_times.len(), 2);
        assert_eq!(p.blocked_times[0], base.blocked_times[0]);
        let block = &p.blocked_times[1];
        assert_eq!(block.label, "Blocked time");
        assert_eq!(block.days, DaySet::TUESDAY);
        assert_eq!((block.start, block.end), (1080, 1200));
    }
    let both = DaySet::MONDAY.union(DaySet::TUESDAY);
    let draft = interpret("Work Monday, Tuesday 6-8pm").unwrap();
    assert_eq!(draft.applied(&base).blocked_times[1].days, both);
    let draft = interpret("No classes on Monday, Tuesday").unwrap();
    assert_eq!(draft.applied(&base).days_off, both);
}

#[test]
fn timed_exclusions_reserve_only_the_interval() {
    let base = existing_survey();
    for text in [
        "No classes on Monday from 6pm to 8pm",
        "No classes on Monday between 6pm and 8pm",
        "Nothing on Monday: 6-8pm",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.days_off, None, "{text}");
        assert_eq!(draft.filled_count(), 1, "{text}");
        let mut p = draft.applied(&base);
        let block = p.blocked_times.pop().unwrap();
        assert_eq!(block.days, DaySet::MONDAY, "{text}");
        assert_eq!((block.start, block.end), (1080, 1200), "{text}");
        assert_eq!(block.strength, PreferenceStrength::Required);
        assert!(!block.overlaps(DaySet::MONDAY, 540, 600));
        assert_eq!(p, base, "{text}");
    }

    let draft = interpret("No classes Monday 6-8pm, Wednesdays off").unwrap();
    let p = draft.applied(&base);
    assert_eq!(p.days_off, DaySet::WEDNESDAY);
    assert_eq!(p.days_off_strength, PreferenceStrength::Preferred);

    let draft = interpret("No classes on Monday from 8pm to 6pm, hybrid classes").unwrap();
    assert_eq!(draft.applied(&base), base);
}

#[test]
fn malformed_intervals_do_not_turn_into_days_off() {
    let base = existing_survey();
    let mut lunch_only = base.clone();
    lunch_only.lunch = Some(LunchBreak::default());
    for text in [
        "No classes on Monday from 6:xx to 8pm",
        "No classes on Monday between 6:xx and 8pm",
        "No classes on Monday between 6pm and 8:xx",
        "No classes on Monday between 6pm to 8pm",
        "No classes on Monday 6:xx-8pm",
        "No classes on Monday from 6pm",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, lunch")).unwrap();
        assert_eq!(draft.applied(&base), lunch_only, "{text}");
    }
    let draft = interpret("No classes on Monday from 6:xx to 8pm, Fridays off").unwrap();
    assert_eq!(draft.applied(&base), base);
}

#[test]
fn end_times_keep_explicit_clocks_and_infer_afternoon() {
    for (text, end) in [
        ("done by 5", "17:00"),
        ("Done by 5:3", "17:03"),
        ("Done by 5:3 a.m.", "05:03"),
        ("finish by 5:30 and lunch", "17:30"),
        ("out by 5 a.m.", "05:00"),
        ("out by 5 a. m.", "05:00"),
        ("end by 05:00", "05:00"),
        ("no classes after 6 p.m. please", "18:00"),
        ("nothing after noon", "12:00"),
        ("done by 1730", "17:30"),
        ("done by midnight", "24:00"),
    ] {
        assert_eq!(
            interpret(text).unwrap().latest_end.as_deref(),
            Some(end),
            "{text}"
        );
    }
    let draft = interpret("no classes before 1 pm and done by 5").unwrap();
    let p = draft.applied(&SchedulePreferences::default());
    assert_eq!(p.earliest_start.unwrap().minutes, 780);
    assert_eq!(p.latest_end.unwrap().minutes, 1020);
}

#[test]
fn clock_tokens_are_consumed_before_inferring_the_hour() {
    let base = existing_survey();
    for clock in ["5:", "5:xx", "5:60", "5:123", "5:30:10", "5:3pmx", "5.5"] {
        let text = format!("Done by {clock}, hybrid classes");
        let draft = interpret(&text).unwrap();
        assert!(draft.latest_end.is_none(), "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    let draft = interpret("Nothing before 9:4, done by 5:3.").unwrap();
    let p = draft.applied(&base);
    assert_eq!(p.earliest_start.unwrap().minutes, 544);
    assert_eq!(p.latest_end.unwrap().minutes, 1023);
}

#[test]
fn malformed_clocks_do_not_supply_partial_limits_or_blocks() {
    let base = existing_survey();
    for text in [
        "Done by 5/30",
        "Done by 5 pm/30",
        "Nothing before 10/15",
        "Work Tuesdays 6-8/30",
        "Work Tuesdays 6-8 p.m./30",
        "Work Tuesdays 6/30-8pm",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.filled_count(), 1, "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }
}

#[test]
fn malformed_meridiems_do_not_leave_a_bare_clock() {
    let base = existing_survey();
    for text in [
        "Done by 5 amx",
        "Done by 5 a. mx",
        "Done by 5:3pmx",
        "Nothing before 10 A.Mx",
        "Work Tuesdays 6-8 pmx",
        "Work Tuesdays 6-8 p. mx",
        "Work Tuesdays 6-8 P.M2",
        "Work Tuesdays 6 amx-8",
        "No classes on Monday from 6pm to 8 pmx",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.filled_count(), 1, "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    for text in ["Done by 5 and lunch", "Done by 5 p.m. and lunch"] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.latest_end.as_deref(), Some("17:00"), "{text}");
        assert!(draft.applied(&base).lunch.is_some(), "{text}");
    }
}

#[test]
fn trailing_pm_can_finish_a_shift_anywhere_in_the_five_oclock_hour() {
    let base = existing_survey();
    for (text, start, end) in [
        ("Work Tuesdays 9-5pm", 540, 1020),
        ("Work Tuesdays 9-5:30pm", 540, 1050),
        ("Work Tuesdays 9:15-5:59pm", 555, 1079),
        ("Work Tuesdays 6-8pm", 1080, 1200),
        ("Work Tuesdays 6-8 p. m.", 1080, 1200),
    ] {
        let draft = interpret(&format!("{text}, I need lunch")).unwrap();
        let p = draft.applied(&base);
        assert!(p.lunch.is_some());
        assert_eq!(p.blocked_times.len(), 2, "{text}");
        let block = &p.blocked_times[1];
        assert_eq!(block.days, DaySet::TUESDAY);
        assert_eq!((block.start, block.end), (start, end), "{text}");
    }
}

#[test]
fn shifts_can_have_a_bare_afternoon_or_evening_finish() {
    let base = existing_survey();
    let mut lunch_only = base.clone();
    lunch_only.lunch = Some(LunchBreak::default());
    for (range, start, end) in [
        ("9am-5", 540, 1020),
        ("9am-5:30", 540, 1050),
        ("9:15 a.m. to 5:59", 555, 1079),
        ("9am-11", 540, 660),
        ("6pm-8", 1080, 1200),
        ("6 p. m. to 8:30", 1080, 1230),
        ("9-5", 540, 1020),
        ("9:15-5:30", 555, 1050),
    ] {
        let draft = interpret(&format!("Work Tuesdays {range}, lunch")).unwrap();
        assert_eq!(draft.filled_count(), 2, "{range}");
        let mut p = draft.applied(&base);
        let block = p.blocked_times.pop().unwrap();
        assert_eq!(block.label, "Work");
        assert_eq!(block.days, DaySet::TUESDAY);
        assert_eq!((block.start, block.end), (start, end), "{range}");
        assert_eq!(p, lunch_only, "{range}");
    }
    for range in [
        "9am-5am",
        "9am-9",
        "9am-9am",
        "9am-05",
        "9am-05:30",
        "09:00-5",
        "6pm-6",
        "6pm-08",
        "8pm-6",
        "6pm-8am",
        "9-05",
    ] {
        let draft = interpret(&format!("Work Tuesdays {range}, lunch")).unwrap();
        assert_eq!(draft.blocked_times, None, "{range}");
        assert_eq!(draft.applied(&base), lunch_only, "{range}");
    }
}

#[test]
fn direct_drafts_repair_equal_morning_endpoints_like_swift() {
    let draft = PreferencesDraft {
        blocked_times: Some(vec![DraftBlock {
            label: "Work".into(),
            days: vec![DraftWeekday::Tuesday],
            start: "06:00".into(),
            end: "06:00".into(),
        }]),
        ..Default::default()
    };
    let p = draft.applied(&existing_survey());
    assert_eq!(p.blocked_times.len(), 2);
    let block = &p.blocked_times[1];
    assert_eq!((block.start, block.end), (360, 1080));
}

#[test]
fn invalid_ranges_and_unrelated_days_do_not_create_blocks() {
    let base = existing_survey();
    for text in [
        "work Tuesdays 25-27",
        "Work Mondays 6-6pm",
        "Work Mondays 6:30-6pm",
        "Work Mondays 6-6",
        "Work Mondays 6:30-6",
        "Work Mondays 6am-6am",
        "Work Mondays 06:00-06:00",
        "Work Mondays 8pm-6pm",
        "Work Mondays 18:00-08:00",
        "Work Mondays 6-8:xx",
        "Work Mondays 6-8:30:10",
        "Fridays off, work 6-8pm",
        "work someday 6-8pm",
    ] {
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert!(draft.blocked_times.is_none(), "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    let draft = interpret("work Fridays 6 am-8 pm").unwrap();
    assert_eq!(draft.blocked_times.unwrap()[0].start, "06:00");
    let draft = interpret("Work Mondays 6am-6pm and Lab Tuesdays 9-5pm").unwrap();
    let blocks = draft.applied(&base).blocked_times;
    assert_eq!((blocks[1].start, blocks[1].end), (360, 1080));
    assert_eq!((blocks[2].start, blocks[2].end), (540, 1020));
}

#[test]
fn class_and_hour_caps_count_as_one_setting() {
    let draft = interpret("No more than three classes a day and at most 5 hours of class each day")
        .unwrap();
    assert_eq!(draft.filled_count(), 1);
    let p = draft.applied(&SchedulePreferences::default());
    assert_eq!(p.max_classes_per_day, Some(3));
    assert_eq!(p.max_minutes_per_day, Some(300));
    let base = existing_survey();
    for text in [
        "9 classes per day",
        "13 hours a day",
        "at least 3 classes a day",
        "More than 3 classes a day",
        "More than three classes per day",
        "Minimum of two hours a day",
        "3 classes a day minimum",
        "4 hours daily or more",
        "Three classes a day at least",
        "4 hours daily at a minimum",
        "Over 4 hours a day",
        "At most 2.5 hours a day",
        "At most 1/2 hours a day",
        "2-3 classes a day",
        "Twenty one hours a day",
        "2 classes per week",
        "0 hours daily",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    let draft = interpret("More than 3 classes a day but at most five hours daily").unwrap();
    let p = draft.applied(&base);
    assert_eq!(p.max_classes_per_day, base.max_classes_per_day);
    assert_eq!(p.max_minutes_per_day, Some(300));
}

#[test]
fn trailing_minima_leave_independent_caps_intact() {
    let base = existing_survey();
    let draft = interpret("3 classes a day minimum and 4 hours daily or more, hybrid").unwrap();
    assert_eq!(draft.max_classes_per_day, None);
    assert_eq!(draft.max_hours_per_day, None);
    assert_eq!(draft.applied(&base), base);

    for text in [
        "3 classes a day minimum but at most five hours daily",
        "At most five hours daily and 4 hours daily or more",
        "4 hours daily or more, at most five hours daily",
    ] {
        let mut expected = base.clone();
        expected.max_minutes_per_day = Some(300);
        assert_eq!(interpret(text).unwrap().applied(&base), expected, "{text}");
    }
}

#[test]
fn punctuated_minima_do_not_set_or_erase_daily_caps() {
    let base = existing_survey();
    for text in [
        "3 classes a day, minimum",
        "4 hours daily (minimum)",
        "3 classes a day, at minimum",
        "4 hours daily (at minimum)",
        "3 classes a day, at the very least",
        "3 classes a day at the very least",
        "3 classes a day (at the very least)",
        "3 classes a day at the least",
        "3 classes a day, at the least",
        "3 classes a day (at the least)",
        "3 classes a day, at the very least please",
        "3 classes a day as a bare minimum",
        "Three classes per day, at least",
        "Four hours daily (or more)",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.applied(&base), base, "{text}");
    }

    let mut expected = base.clone();
    expected.max_minutes_per_day = Some(300);
    for text in [
        "3 classes a day, minimum, at most five hours daily",
        "3 classes a day, at minimum, at most five hours daily",
        "3 classes a day, at the very least, at most five hours daily",
        "3 classes a day at the least, at most five hours daily",
        "At most five hours daily and 3 classes a day (at the very least)",
        "At most five hours daily and 4 hours daily (minimum)",
        "4 hours daily (minimum), at most five hours daily",
        "At most five hours daily, minimum 3 classes a day",
        "At most five hours daily, at least 3 classes a day",
    ] {
        assert_eq!(interpret(text).unwrap().applied(&base), expected, "{text}");
    }
    let mut expected = base.clone();
    expected.max_classes_per_day = Some(2);
    let draft = interpret("4 hours daily (at minimum) but at most 2 classes a day").unwrap();
    assert_eq!(draft.applied(&base), expected);
}

#[test]
fn denied_caps_do_not_override_the_survey_or_a_separate_maximum() {
    let base = existing_survey();
    let mut hours_only = base.clone();
    hours_only.max_minutes_per_day = Some(300);
    for text in [
        "I don't want a maximum of 2 classes a day",
        "I dont want a maximum of 2 classes a day",
        "Do not limit me to 2 classes a day",
        "I don't want only 2 classes a day",
        "I never want 2 classes a day",
        "I don't think I want a maximum of 2 classes a day",
        "There is no need to limit me to 2 classes a day",
        "No maximum of 2 classes a day",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text} but at most 5 hours daily")).unwrap();
        assert_eq!(draft.applied(&base), hours_only, "{text}");
    }
    let mut classes_only = base.clone();
    classes_only.max_classes_per_day = Some(2);
    for text in [
        "I don't want more than 2 classes a day",
        "I dont want more than 2 classes a day",
        "Not more than 2 classes a day",
        "I want a maximum of 2 classes a day",
        "I don't like long days so max 2 classes a day",
        "I can't focus for long because I want only 2 classes a day",
        "No Fridays with a max of 2 classes a day",
    ] {
        assert_eq!(
            interpret(text).unwrap().applied(&base),
            classes_only,
            "{text}"
        );
    }
}

#[test]
fn daily_hour_caps_use_swift_quantity_cues() {
    assert!(matches!(
        interpret("eleven hours a day"),
        Err(InterpretError::NothingFound)
    ));
    for text in ["11 hours a day", "at most eleven hours a day"] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.max_hours_per_day, Some(11));
        let p = draft.applied(&existing_survey());
        assert_eq!(p.max_minutes_per_day, Some(660));
    }
}

#[test]
fn avoided_times_win_without_overwriting_other_preferences() {
    let base = existing_survey();
    let draft = interpret("I like mornings but avoid early mornings and prefer evenings").unwrap();
    let mut expected = base.clone();
    expected.set_band(TimeBand::EarlyMorning, TimePreference::Avoid);
    expected.set_band(TimeBand::Morning, TimePreference::Prefer);
    expected.set_band(TimeBand::Evening, TimePreference::Prefer);
    assert_eq!(draft.applied(&base), expected);
    assert_eq!(draft.filled_count(), 2);
    let draft = interpret("No mornings, prefer afternoons, avoid nights").unwrap();
    assert_eq!(draft.preferred_times, Some(vec![DraftTime::Afternoon]));
    assert_eq!(
        draft.avoided_times,
        Some(vec![
            DraftTime::EarlyMorning,
            DraftTime::Morning,
            DraftTime::Night
        ])
    );
    assert!(interpret("nothing before 10 in the morning")
        .unwrap()
        .preferred_times
        .is_none());
}

#[test]
fn coordinated_bands_inherit_avoidance_and_ignore_work_hours() {
    let mut base = existing_survey();
    base.set_band(TimeBand::Evening, TimePreference::Prefer);
    let mut expected = base.clone();
    for band in [TimeBand::EarlyMorning, TimeBand::Morning, TimeBand::Evening] {
        expected.set_band(band, TimePreference::Avoid);
    }
    for text in [
        "Avoid mornings and evenings",
        "Avoid mornings, evenings, and nights",
        "Avoid mornings or evenings but prefer midday",
    ] {
        assert_eq!(interpret(text).unwrap().applied(&base), expected, "{text}");
    }
    for text in [
        "I work nights",
        "Mornings are when I work",
        "Nights I work",
        "Mornings and evenings are my shifts",
        "Afternoons, evenings and nights are for work",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.preferred_times, None, "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    for text in [
        "I work nights and evenings and prefer midday",
        "Mornings are when I work, prefer midday",
        "Practice on Monday mornings, hybrid classes",
    ] {
        assert_eq!(interpret(text).unwrap().applied(&base), base, "{text}");
    }
}

#[test]
fn denied_preferences_leave_time_bands_unchanged() {
    let base = existing_survey();
    let mut preferred = base.clone();
    preferred.set_band(TimeBand::Night, TimePreference::Prefer);
    for text in [
        "I don't prefer nights",
        "I dont prefer nights",
        "I dont ever prefer nights",
        "I wouldnt prefer nights",
        "I don't ever prefer nights",
        "I do not usually prefer nights",
        "I don’t usually ever prefer nights or evenings",
        "I do not prefer nights or evenings",
        "I don’t really prefer nights, mornings and evenings",
        "I never prefer nights",
        "I don't think I prefer nights",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.preferred_times, None, "{text}");
        assert_eq!(draft.avoided_times, None, "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
        assert_eq!(draft.applied(&preferred), preferred, "{text}");
    }
    for text in [
        "I prefer nights",
        "I don't prefer mornings but prefer nights",
        "I don't ever prefer mornings but I prefer nights",
        "I do not usually prefer mornings and prefer nights",
        "I don't prefer mornings because I prefer nights",
        "I can't focus early so I prefer nights",
        "I'm not an early riser I prefer nights",
    ] {
        assert_eq!(interpret(text).unwrap().applied(&base), preferred, "{text}");
    }
    for text in [
        "I don't want nights",
        "I dont want nights",
        "I dont like nights",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.applied(&preferred), base, "{text}");
        assert_eq!(draft.applied(&base), base, "{text}");
    }
    assert_eq!(
        interpret("I want nights").unwrap().applied(&base),
        preferred
    );
}

#[test]
fn standalone_time_lists_and_explicit_cues_still_express_preferences() {
    use DraftTime::*;
    for text in [
        "Mornings and evenings",
        "Mornings, evenings.",
        "I prefer mornings or evenings",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(
            draft.preferred_times,
            Some(vec![EarlyMorning, Morning, Evening]),
            "{text}"
        );
    }
}

#[test]
fn survey_options_and_seat_polarity() {
    let draft =
        interpret("I want fewer days, time to walk, hybrid classes and no waitlists").unwrap();
    assert_eq!(draft.layout, Some(DraftLayout::FewerDays));
    assert_eq!(draft.breaks, Some(DraftBreaks::TimeToWalk));
    assert_eq!(draft.format, Some(DraftFormat::Hybrid));
    assert_eq!(draft.seats, Some(DraftSeats::OpenSeatsOnly));
    let draft = interpret(
        "Spread my classes out, in-person, wait lists are fine, avoid back-to-back classes",
    )
    .unwrap();
    assert_eq!(draft.layout, Some(DraftLayout::SpreadOut));
    assert_eq!(draft.breaks, Some(DraftBreaks::AvoidBackToBack));
    assert_eq!(draft.format, Some(DraftFormat::InPerson));
    assert_eq!(draft.seats, Some(DraftSeats::WaitlistOk));
}

#[test]
fn waitlists_require_a_clear_choice() {
    let open_only = existing_survey();
    let mut waitlists = open_only.clone();
    waitlists.seats = SeatPolicy::WaitlistOk;
    for text in [
        "Avoid wait lists",
        "Never accept waitlists",
        "I never allow wait lists",
        "Waitlists are never OK",
        "Don't include wait-lists",
        "Dont include waitlists",
        "I cant accept waitlists",
        "I wont accept waitlists",
        "Im not okay with waitlists",
        "I'm not okay with waitlists",
        "Waitlists are not fine",
        "Only sections with open seats",
        "Open seats only",
    ] {
        let draft = interpret(text).unwrap();
        assert_eq!(draft.seats, Some(DraftSeats::OpenSeatsOnly), "{text}");
        assert_eq!(draft.applied(&waitlists), open_only, "{text}");
        assert_eq!(draft.applied(&open_only), open_only, "{text}");
    }
    for text in [
        "Waitlists are fine if no open seats",
        "If no open seats, wait lists are OK",
        "I'm okay with a wait-list",
        "I don't mind waitlists",
        "I dont mind waitlists",
        "I accept waitlists",
        "Are waitlists allowed? Waitlists are fine.",
    ] {
        assert_eq!(
            interpret(text).unwrap().applied(&open_only),
            waitlists,
            "{text}"
        );
    }
    for text in [
        "Waitlists",
        "Check the wait list",
        "No open seats",
        "Are waitlists allowed?",
        "Are waitlists allowed",
        "Waitlists allowed?",
        "Do you accept waitlists?",
        "I wonder if waitlists are allowed",
    ] {
        assert!(
            matches!(interpret(text), Err(InterpretError::NothingFound)),
            "{text}"
        );
        let draft = interpret(&format!("{text}, hybrid classes")).unwrap();
        assert_eq!(draft.seats, None, "{text}");
        assert_eq!(draft.applied(&waitlists), waitlists);
        assert_eq!(draft.applied(&open_only), open_only);
    }
}

fn with_lunch(base: &SchedulePreferences) -> SchedulePreferences {
    let mut survey = base.clone();
    survey.lunch = Some(LunchBreak::default());
    survey
}

// Assert that the text leaves the survey alone, with and without lunch.
fn assert_unchanged(text: &str) {
    let base = existing_survey();
    assert!(
        matches!(interpret(text), Err(InterpretError::NothingFound)),
        "{text}: {:?}",
        interpret(text)
    );
    let draft = interpret(&format!("{text}, lunch")).unwrap();
    assert_eq!(draft.applied(&base), with_lunch(&base), "{text}");
}

fn assert_block(text: &str, label: &str, days: DaySet, start: i32, end: i32) {
    let base = existing_survey();
    for (text, mut expected) in [
        (text.to_string(), base.clone()),
        (format!("{text}, lunch"), with_lunch(&base)),
    ] {
        let mut p = interpret(&text)
            .unwrap_or_else(|_| panic!("nothing found in {text}"))
            .applied(&base);
        assert_eq!(p.blocked_times.len(), 2, "{text}");
        let block = p.blocked_times.pop().unwrap();
        assert_eq!(block.label, label, "{text}");
        assert_eq!(block.days, days, "{text}");
        assert_eq!((block.start, block.end), (start, end), "{text}");
        expected.blocked_times.truncate(1);
        assert_eq!(p, expected, "{text}");
    }
}

#[test]
fn any_wording_after_a_weekday_heading_keeps_the_limit_local() {
    for text in [
        "On Mondays, I don't want classes before 10",
        "On Mondays, I dont want classes before 10",
        "On Mondays, I can't start before 10",
        "On Mondays, I need my classes done by 5",
        "On Mondays, my classes should be done by 5",
        "On Mondays I can't start before 10",
        "Mondays: I can't start before 10 a.m.",
        "Every Monday I have practice so I need to be done by 5",
        "On Mondays, if possible, I can't start before 10",
        "On Mondays, I can't start before 10 and need to be done by 5",
        "On Mondays, no classes before 10 or after 5",
        "I can't start before 10 on Mondays",
        "My classes should be done by 5 on Mondays",
        "No classes before 10 or after 5 on Mondays",
        "I don't want nights on Mondays",
        "On Mondays, I don't want nights",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn a_separate_request_after_a_weekday_stays_global() {
    let base = existing_survey();
    for (text, day) in [
        ("Mondays off and I need to be done by 5", DaySet::MONDAY),
        ("Mondays off so I need to be done by 5", DaySet::MONDAY),
        ("No Mondays, I need to be done by 5", DaySet::MONDAY),
        ("No classes on Mondays, done by 5", DaySet::MONDAY),
        ("I need to be done by 5, Mondays off", DaySet::MONDAY),
    ] {
        let p = interpret(text).unwrap().applied(&base);
        assert_eq!(p.days_off, day, "{text}");
        assert_eq!(p.latest_end.unwrap().minutes, 1020, "{text}");
    }
    let p = interpret("I can't start before 10 on Mondays, ideally done by 5")
        .unwrap()
        .applied(&base);
    assert_eq!(p.earliest_start, base.earliest_start);
    assert_eq!(
        p.latest_end,
        Some(TimeLimit {
            minutes: 1020,
            strength: PreferenceStrength::Preferred,
        })
    );
    let p = interpret("Work Tuesdays 6pm-8pm, I can't start before 10")
        .unwrap()
        .applied(&base);
    assert_eq!(p.earliest_start.unwrap().minutes, 600);
    assert_eq!(p.blocked_times.len(), 2);
}

#[test]
fn evening_windows_accept_a_dash_after_between() {
    assert_block(
        "No classes on Monday between 6-8pm",
        "Blocked time",
        DaySet::MONDAY,
        1080,
        1200,
    );
    assert_block(
        "Work Tuesdays between 6pm-8pm",
        "Work",
        DaySet::TUESDAY,
        1080,
        1200,
    );
}

#[test]
fn part_of_a_day_is_not_a_whole_day_off() {
    for text in [
        "No classes on Monday mornings",
        "No classes on Monday and Wednesday evenings",
        "No classes on Monday or Wednesday evenings",
        "No classes on Mondays in the morning",
        "No Monday mornings",
        "Monday mornings off",
        "No classes on Monday until 10",
        "No morning classes on Monday",
    ] {
        assert_unchanged(text);
    }
    let base = existing_survey();
    let draft = interpret("I need Monday mornings off, Fridays off").unwrap();
    assert_eq!(draft.applied(&base), base);
    let draft = interpret("No classes on Monday mornings, Wednesdays off").unwrap();
    let mut expected = base.clone();
    expected.days_off = DaySet::WEDNESDAY;
    assert_eq!(draft.applied(&base), expected);
    let draft = interpret("No classes on Monday mornings and Wednesdays").unwrap();
    expected.days_off_strength = PreferenceStrength::Required;
    assert_eq!(draft.applied(&base), expected);
}

#[test]
fn common_work_shifts_are_kept_with_lunch() {
    for (range, start, end) in [
        ("8-5", 480, 1020),
        ("8-4", 480, 960),
        ("9-6", 540, 1080),
        ("12-5", 720, 1020),
        ("8-5pm", 480, 1020),
        ("noon-5", 720, 1020),
        ("noon-5pm", 720, 1020),
        ("7-3", 420, 900),
        ("6-2", 360, 840),
        ("8-6", 480, 1080),
        ("8-6pm", 480, 1080),
        ("830-530", 510, 1050),
        ("7-11", 420, 660),
        ("8-midnight", 1200, 1440),
    ] {
        assert_block(
            &format!("Work Tuesdays {range}"),
            "Work",
            DaySet::TUESDAY,
            start,
            end,
        );
    }
}

#[test]
fn bare_early_ranges_resolve_to_the_afternoon() {
    for (text, start, end) in [
        ("work Tuesdays 1-5", 780, 1020),
        ("work Tuesdays 1\u{2013}5", 780, 1020),
        ("work Tuesdays 6-8", 1080, 1200),
        ("work Tuesday evenings 7-9", 1140, 1260),
        ("work Tuesday mornings 6-8", 360, 480),
        ("work Tuesdays 1am-5am", 60, 300),
        ("work Tuesdays 1am-5", 60, 300),
        ("work Tuesdays 01:00-05:00", 60, 300),
        ("work Tuesdays 6-12", 360, 720),
    ] {
        assert_block(text, "work", DaySet::TUESDAY, start, end);
    }
    assert!(InterpretError::NothingFound
        .message()
        .contains("work Tuesdays 1-5"));
}

#[test]
fn commitments_can_name_the_activity_after_the_weekday() {
    let both = DaySet::TUESDAY.union(DaySet::THURSDAY);
    for (text, label, days, start, end) in [
        (
            "On Tuesdays I work 9am-5pm",
            "work",
            DaySet::TUESDAY,
            540,
            1020,
        ),
        (
            "Tuesdays I work 6pm-8pm",
            "work",
            DaySet::TUESDAY,
            1080,
            1200,
        ),
        (
            "I work Tuesdays 9am-5pm",
            "work",
            DaySet::TUESDAY,
            540,
            1020,
        ),
        (
            "On Tuesdays, I work 8-5",
            "work",
            DaySet::TUESDAY,
            480,
            1020,
        ),
        (
            "Tuesday evenings I work 6-8pm",
            "work",
            DaySet::TUESDAY,
            1080,
            1200,
        ),
        (
            "On Tuesdays and Thursdays I have robotics club from 6 to 8pm",
            "robotics club",
            both,
            1080,
            1200,
        ),
        (
            "I work 9am-5pm on Tuesdays",
            "work",
            DaySet::TUESDAY,
            540,
            1020,
        ),
        (
            "Work Tuesday evenings 6-8pm",
            "Work",
            DaySet::TUESDAY,
            1080,
            1200,
        ),
        (
            "On Tuesdays I can't take classes 6-8pm",
            "Blocked time",
            DaySet::TUESDAY,
            1080,
            1200,
        ),
        (
            "No classes 6-8pm on Tuesdays",
            "Blocked time",
            DaySet::TUESDAY,
            1080,
            1200,
        ),
    ] {
        assert_block(text, label, days, start, end);
    }
}

#[test]
fn hours_in_another_request_do_not_claim_a_weekday() {
    let base = existing_survey();
    for text in [
        "Fridays off, work 6-8pm",
        "No Fridays, work 6-8pm",
        "Fridays off and work 6-8pm",
        "Tuesdays I don't work 6-8pm",
        "On Tuesdays I want classes 9am-5pm",
        "On Tuesdays I take 2-3 classes",
        "I like Fridays and work 6-8pm",
    ] {
        let draft = interpret(&format!("{text}, lunch")).unwrap();
        assert_eq!(draft.blocked_times, None, "{text}");
        assert_eq!(
            draft.applied(&base).blocked_times,
            base.blocked_times,
            "{text}"
        );
    }
    let p = interpret("No classes on Monday, Tuesday I work 6-8pm")
        .unwrap()
        .applied(&base);
    assert_eq!(p.days_off, DaySet::MONDAY);
    assert_eq!(p.blocked_times[1].days, DaySet::TUESDAY);
    let p = interpret("Work 6-8pm on Tuesdays and Fridays off")
        .unwrap()
        .applied(&base);
    assert_eq!(p.days_off, DaySet::FRIDAY);
    assert_eq!(p.blocked_times[1].days, DaySet::TUESDAY);
}

#[test]
fn a_trailing_morning_is_part_of_the_weekday_exclusion() {
    assert_unchanged("No classes before 10 on Monday mornings");
}

#[test]
fn a_trailing_morning_is_part_of_the_weekday_start_restriction() {
    assert_unchanged("I can't start before 10 on Monday mornings");
}

#[test]
fn a_trailing_morning_is_part_of_the_weekday_start_request() {
    assert_unchanged("Start after 10 on Monday mornings");
}

#[test]
fn a_trailing_evening_is_part_of_the_weekday_end_request() {
    assert_unchanged("Done by 5 on Friday evenings");
}

#[test]
fn a_trailing_afternoon_is_part_of_the_weekday_exclusion() {
    assert_unchanged("No classes after 5 on Friday afternoons");
}

#[test]
fn a_trailing_band_can_qualify_a_list_of_weekdays() {
    assert_unchanged("No classes before 10 on Monday, Tuesday mornings");
}

#[test]
fn a_weekday_end_request_preserves_an_earlier_lunch_request() {
    let base = existing_survey();
    let draft = interpret("I want lunch, done by 5 on Friday evenings").unwrap();
    assert_eq!(draft.applied(&base), with_lunch(&base));
}

#[test]
fn a_range_after_a_weekday_band_still_creates_a_block() {
    assert_block(
        "before 10 on Monday mornings 6-8pm",
        "Blocked time",
        DaySet::MONDAY,
        1080,
        1200,
    );
}

#[test]
fn cant_work_leaves_the_slot_open() {
    assert_unchanged("On Tuesdays I can't work 6-8pm");
}

#[test]
fn cannot_work_leaves_the_slot_open() {
    assert_unchanged("On Tuesdays I cannot work 6-8pm");
}

#[test]
fn cant_work_without_an_apostrophe_leaves_the_slot_open() {
    assert_unchanged("On Tuesdays I cant work 6-8pm");
}

#[test]
fn denied_work_before_the_weekday_leaves_the_slot_open() {
    assert_unchanged("I can't work 6-8pm on Tuesdays");
    assert_unchanged("I can't work Tuesdays 6-8pm");
}

#[test]
fn no_work_leaves_the_slot_open() {
    assert_unchanged("On Tuesdays I have no work 6-8pm");
}

#[test]
fn denied_activities_after_scheduling_verbs_leave_the_slot_open() {
    for text in [
        "On Tuesdays I can't do my shift 6-8pm",
        "On Tuesdays I can not attend practice 6-8pm",
        "On Tuesdays I cannot make the club meeting 6-8pm",
        "On Tuesdays I have no lab 6-8pm",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn bare_scheduling_denials_still_exclude_the_slot() {
    for text in [
        "On Tuesdays I can't do 6-8pm",
        "On Tuesdays I cannot make 6-8pm",
        "On Tuesdays I can't attend lectures 6-8pm",
    ] {
        assert_block(text, "Blocked time", DaySet::TUESDAY, 1080, 1200);
    }
}

#[test]
fn a_limit_after_a_weekday_band_stays_local() {
    assert_unchanged("No classes on Monday morning before 10");
}

#[test]
fn a_second_exclusion_continues_the_weekday_heading() {
    assert_unchanged("No classes on Monday before 10 and no classes after 5");
}

#[test]
fn a_comma_can_join_limits_under_a_weekday_heading() {
    assert_unchanged("On Mondays, no classes before 10, no classes after 5");
}

#[test]
fn my_classes_can_continue_a_weekday_limit() {
    assert_unchanged("On Mondays, I start after 10 and my classes should be done by 5");
}

#[test]
fn a_new_personal_request_ends_a_weekday_limit() {
    let base = existing_survey();
    let mut expected = base.clone();
    expected.latest_end = Some(TimeLimit {
        minutes: 1020,
        strength: PreferenceStrength::Required,
    });
    for text in [
        "No classes on Monday before 10 and I need to be done by 5",
        "On Mondays, no classes before 10, I need to be done by 5",
        "On Mondays, I start after 10 and my job means I must be done by 5",
    ] {
        assert_eq!(interpret(text).unwrap().applied(&base), expected, "{text}");
    }
}

#[test]
fn a_parenthesized_exclusion_blocks_only_the_named_hours() {
    assert_block(
        "No classes on Monday morning (8-10am)",
        "Blocked time",
        DaySet::MONDAY,
        480,
        600,
    );
}

#[test]
fn at_can_introduce_an_exclusion_after_a_band() {
    assert_block(
        "No classes on Monday morning at 8-10am",
        "Blocked time",
        DaySet::MONDAY,
        480,
        600,
    );
}

#[test]
fn at_can_introduce_an_exclusion_after_a_weekday() {
    assert_block(
        "No classes on Monday at 6-8pm",
        "Blocked time",
        DaySet::MONDAY,
        1080,
        1200,
    );
}

#[test]
fn unexpected_qualifiers_and_invalid_ranges_do_not_require_a_day_off() {
    assert_block(
        "No classes on Monday during the hours 6-8pm",
        "Blocked time",
        DaySet::MONDAY,
        1080,
        1200,
    );
    let base = existing_survey();
    for text in [
        "No classes on Monday morning (8-10:xx)",
        "No classes on Monday at 8pm-6pm",
        "No classes on Monday during the hours 6:xx-8pm",
    ] {
        assert_unchanged(text);
        let draft = interpret(&format!("{text}, Fridays off")).unwrap();
        assert_eq!(draft.applied(&base), base, "{text}");
    }
}

fn assert_class_minimum(text: &str) {
    assert_unchanged(text);
    let base = existing_survey();
    let mut expected = base.clone();
    expected.max_minutes_per_day = Some(300);
    let draft = interpret(&format!("{text}, at most five hours daily")).unwrap();
    assert_eq!(draft.applied(&base), expected, "{text}");
}

#[test]
fn an_absolute_minimum_does_not_cap_classes() {
    assert_class_minimum("3 classes a day, at an absolute minimum");
}

#[test]
fn a_minimum_after_a_semicolon_does_not_cap_classes() {
    assert_class_minimum("3 classes a day; at the very least");
}

#[test]
fn a_minimum_after_a_dash_does_not_cap_classes() {
    assert_class_minimum("3 classes a day \u{2013} at the very least");
    assert_class_minimum("3 classes a day \u{2014} (at an absolute minimum)");
    assert_class_minimum("3 classes a day \u{2212} at the very least");
    assert_class_minimum("3 classes a day; (minimum)");
}

#[test]
fn an_article_before_a_standalone_minimum_does_not_cap_classes() {
    assert_class_minimum("3 classes a day, a minimum");
    assert_class_minimum("3 classes a day, an absolute minimum");
    assert_class_minimum("3 classes a day (a bare minimum)");
}

#[test]
fn a_separate_minimum_with_an_article_keeps_the_cap_before_it() {
    let base = existing_survey();
    let mut expected = base.clone();
    expected.max_classes_per_day = Some(3);
    let draft = interpret("At most 3 classes a day, a minimum of 2 hours daily").unwrap();
    assert_eq!(draft.applied(&base), expected);
}

#[test]
fn denied_availability_before_a_weekday_blocks_the_hours() {
    for text in [
        "I'm not available Tuesdays 6-8pm",
        "I won't be available Tuesdays 6-8pm",
        "I can't be on campus Tuesdays 6-8pm",
        "I can't come to campus Tuesdays 6-8pm",
        "Please don't schedule anything Tuesdays 6-8pm",
        "I'm not available 6-8pm on Tuesdays",
        "I can't take classes or labs Tuesdays 6-8pm",
    ] {
        assert_block(text, "Blocked time", DaySet::TUESDAY, 1080, 1200);
    }
}

#[test]
fn denied_availability_after_a_weekday_blocks_the_hours() {
    for text in [
        "On Tuesdays I can't be on campus 6-8pm",
        "On Tuesdays I'm not available 6-8pm",
        "On Tuesdays I won't be available 6-8pm",
        "On Tuesdays please don't schedule anything 6-8pm",
    ] {
        assert_block(text, "Blocked time", DaySet::TUESDAY, 1080, 1200);
    }
}

#[test]
fn a_commitment_that_cannot_be_missed_blocks_the_hours() {
    for text in [
        "I can't miss choir Tuesdays 6-8pm",
        "I never miss choir Tuesdays 6-8pm",
        "On Tuesdays I can't miss choir 6-8pm",
    ] {
        assert_block(text, "choir", DaySet::TUESDAY, 1080, 1200);
    }
}

#[test]
fn activity_names_can_include_after_and_open() {
    for (text, label) in [
        ("After school job Tuesdays 6-8pm", "After school job"),
        ("Open gym Tuesdays 6-8pm", "Open gym"),
    ] {
        assert_block(text, label, DaySet::TUESDAY, 1080, 1200);
    }
}

#[test]
fn a_denial_in_an_earlier_clause_does_not_drop_a_commitment() {
    let base = existing_survey();
    let mut no_mornings = base.clone();
    no_mornings.set_band(TimeBand::EarlyMorning, TimePreference::Avoid);
    no_mornings.set_band(TimeBand::Morning, TimePreference::Avoid);
    let mut late_start = base.clone();
    late_start.earliest_start = Some(TimeLimit {
        minutes: 600,
        strength: PreferenceStrength::Required,
    });
    for (text, label, expected) in [
        (
            "I don't like mornings because I work Tuesdays 6-8pm",
            "work",
            &no_mornings,
        ),
        (
            "I'm not a morning person so I have choir Tuesdays 6-8pm",
            "choir",
            &no_mornings,
        ),
        (
            "I'm not a morning person I have choir Tuesdays 6-8pm",
            "choir",
            &no_mornings,
        ),
        (
            "I can't start before 10 because I work Tuesdays 6-8pm",
            "work",
            &late_start,
        ),
        (
            "I can't start before 10 since I work Tuesdays 6-8pm",
            "work",
            &late_start,
        ),
    ] {
        let mut p = interpret(text).unwrap().applied(&base);
        assert_eq!(p.blocked_times.len(), 2, "{text}");
        let block = p.blocked_times.pop().unwrap();
        assert_eq!(block.label, label, "{text}");
        assert_eq!(block.days, DaySet::TUESDAY, "{text}");
        assert_eq!((block.start, block.end), (1080, 1200), "{text}");
        assert_eq!(&p, expected, "{text}");
    }
}

#[test]
fn denied_commitments_and_open_hours_still_leave_the_slot_open() {
    for text in [
        "I have no lab Tuesdays 6-8pm",
        "I can't work or study Tuesdays 6-8pm",
        "I don't think I work Tuesdays 6-8pm",
        "I can't be at work Tuesdays 6-8pm",
        "I won't be working Tuesdays 6-8pm",
        "I'm available Tuesdays 6-8pm",
        "I'm not available except Tuesdays 6-8pm",
        "I'm not available outside 6-8pm on Tuesdays",
        "On Tuesdays I'm available 6-8pm",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn hours_offered_for_classes_stay_open() {
    for text in [
        "I'm open to classes Tuesdays 6-8pm",
        "I'm open to evening classes Tuesdays 6-8pm",
        "Available for classes Tuesdays 6-8pm",
        "Free after class Tuesdays 6-8pm",
        "Free for classes Tuesdays 6-8pm",
        "Available after work Tuesdays 6-8pm",
        "I can take classes Tuesdays 6-8pm",
        "I can do Tuesdays 6-8pm",
        "Happy to take classes Tuesdays 6-8pm",
        "I'm okay with classes Tuesdays 6-8pm",
        "On Tuesdays I can take classes 6-8pm",
        "I can take classes after work Tuesdays 6-8pm",
        "I can take classes around my job Tuesdays 6-8pm",
        "I can take classes before my evening shift Tuesdays 6-8pm",
        "After work I can take classes Tuesdays 6-8pm",
        "I can take classes over dinner Tuesdays 6-8pm",
        "I can take dance classes Tuesdays 6-8pm",
        "I can do during practice Tuesdays 6-8pm",
        "I can make it outside my shift Tuesdays 6-8pm",
        "I can take classes Tuesdays 6-8pm if I have to",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn offered_hours_do_not_hide_a_named_commitment() {
    let base = existing_survey();
    let p = interpret("I'm happy to work Tuesdays 6-8pm")
        .unwrap()
        .applied(&base);
    let block = p.blocked_times.last().unwrap();
    assert_eq!(p.blocked_times.len(), 2);
    assert_eq!(
        (block.days, block.start, block.end),
        (DaySet::TUESDAY, 1080, 1200)
    );
    assert_block(
        "I can't do Tuesdays 6-8pm",
        "Blocked time",
        DaySet::TUESDAY,
        1080,
        1200,
    );
}

#[test]
fn a_job_introduced_like_an_offer_is_still_a_commitment() {
    let base = existing_survey();
    for text in [
        "I can take over a shift Tuesdays 6-8pm",
        "I can do after school tutoring Tuesdays 6-8pm",
        "I'm okay with after school work Tuesdays 6-8pm",
        "I can make it through practice Tuesdays 6-8pm",
        "I can take over my brother's shift Tuesdays 6-8pm",
        "I can do after work tutoring Tuesdays 6-8pm",
        "I can do after my shift tutoring Tuesdays 6-8pm",
        "I can do after dinner work Tuesdays 6-8pm",
        "I can do over the shift Tuesdays 6-8pm",
        "I can do after practice babysitting Tuesdays 6-8pm",
        "I can do after band practice tutoring Tuesdays 6-8pm",
    ] {
        let p = interpret(text)
            .unwrap_or_else(|_| panic!("nothing found in {text}"))
            .applied(&base);
        assert_eq!(p.blocked_times.len(), 2, "{text}");
        let block = &p.blocked_times[1];
        let hours = (block.days, block.start, block.end);
        assert_eq!(hours, (DaySet::TUESDAY, 1080, 1200), "{text}");
    }
    for text in [
        "I can take classes after work Tuesdays 6-8pm",
        "I can take classes around my job Tuesdays 6-8pm",
        "I can take classes after work tutoring Tuesdays 6-8pm",
        "I can take classes after soccer practice Tuesdays 6-8pm",
        "I can do after soccer practice Tuesdays 6-8pm",
        "I can do after my dinner shift Tuesdays 6-8pm",
        "I can do over dinner Tuesdays 6-8pm",
        "I can take classes after I finish my shift Tuesdays 6-8pm",
        "I can do evenings once I finish work Tuesdays 6-8pm",
    ] {
        assert_unchanged(text);
    }
}

// Assert every block a request adds after the survey's own block.
fn assert_day_blocks(text: &str, added: &[(&str, DaySet, i32, i32)]) {
    let base = existing_survey();
    for (text, mut expected) in [
        (text.to_string(), base.clone()),
        (format!("{text}, lunch"), with_lunch(&base)),
    ] {
        let mut p = interpret(&text)
            .unwrap_or_else(|_| panic!("nothing found in {text}"))
            .applied(&base);
        let found: Vec<_> = p
            .blocked_times
            .split_off(1)
            .into_iter()
            .map(|b| (b.label, b.days, b.start, b.end))
            .collect();
        let want: Vec<_> = added
            .iter()
            .map(|(label, days, start, end)| (label.to_string(), *days, *start, *end))
            .collect();
        assert_eq!(found, want, "{text}");
        expected.blocked_times.truncate(1);
        assert_eq!(p, expected, "{text}");
    }
}

#[test]
fn later_weekdays_in_a_list_keep_the_meaning_of_the_first() {
    for text in [
        "I'm open to classes Tuesdays 6-8pm and Thursdays 6-8pm",
        "Available for classes Tuesdays 6-8pm, Thursdays 6-8pm",
        "I'm available Tuesdays 6-8pm and Thursdays 6-8pm",
        "I won't be babysitting Tuesdays 6-8pm and Thursdays 6-8pm",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm",
        "I don't have to be at the gym Tuesdays 6-8pm and Thursdays 5-7pm",
        "I can take classes Tuesdays 6-8pm and Thursdays 6-8pm",
        "I can take classes 6-8pm on Tuesdays and 5-7pm on Thursdays",
        "I'm free 2-4pm on Mondays and 6-8pm on Wednesdays",
        "I won't be babysitting 6-8pm on Tuesdays and 6-8pm on Thursdays",
        "I'm open to classes Tuesdays 6-8pm and on Thursdays 6-8pm",
        "I'm open to classes Tuesdays 6-8pm and every Thursday 6-8pm",
        "I'm open to classes Tuesdays 6-8pm and also Thursdays 6-8pm",
        "I can take classes 6-8pm on Tuesdays, 5-7pm on Thursdays and 2-4pm on Fridays",
        "I can take classes Tuesdays 6-8pm and 5-7pm on Thursdays",
        "I can take classes 6-8pm on Tuesdays and Thursdays 5-7pm",
    ] {
        assert_unchanged(text);
    }
    let (tuesday, thursday) = (DaySet::TUESDAY, DaySet::THURSDAY);
    assert_day_blocks(
        "I work Tuesdays 6-8pm and Thursdays 6-8pm",
        &[
            ("work", tuesday, 1080, 1200),
            ("work", thursday, 1080, 1200),
        ],
    );
    assert_day_blocks(
        "I work 6-8pm on Tuesdays and 5-7pm on Thursdays",
        &[
            ("work", tuesday, 1080, 1200),
            ("work", thursday, 1020, 1140),
        ],
    );
    assert_day_blocks(
        "I can't do Tuesdays 6-8pm, Thursdays 5-7pm",
        &[
            ("Blocked time", tuesday, 1080, 1200),
            ("Blocked time", thursday, 1020, 1140),
        ],
    );
}

#[test]
fn a_commitment_named_after_later_hours_is_not_open_time() {
    for text in [
        "I'm free Mondays 2-4pm, Wednesdays 6-8pm I work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm for choir",
        "I'm free 2-4pm on Mondays and 6-8pm on Wednesdays for choir",
        "I can take classes Mondays 2-4pm or Wednesdays 6-8pm for choir",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I have choir practice",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I'm at the gym",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I usually work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I have to work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm for my robotics club",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm (work)",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm (choir)",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm (I have choir)",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I have to take a class",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I also have to go to choir",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I'm at work",
    ] {
        assert_block(text, "Blocked time", DaySet::WEDNESDAY, 1080, 1200);
    }
    for text in [
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm after work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm when I'm not working",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm for math",
        "I can take classes Mondays 2-4pm and Wednesdays 6-8pm if I have to",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm outside of work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm if work allows",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm once I finish work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm unless I have work",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm for dance class",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm for sports marketing",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm work permitting",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm (work permitting)",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm (after work)",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm I'm at home",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm work is canceled",
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm choir is over",
        "I can take classes Tuesdays 6-8pm and Thursdays 6-8pm when I have a ride",
        "I can take classes Tuesdays 6-8pm and Thursdays 6-8pm instead of working",
        "I can take classes Tuesdays 6-8pm and Thursdays 6-8pm near my job",
        "I can take classes Tuesdays 6-8pm and Thursdays 6-8pm for my co-op requirement",
        "I can take classes 6-8pm on Tuesdays and 5-7pm on Thursdays if I have to",
    ] {
        assert_unchanged(text);
    }
    assert_block(
        "I'm free Mondays 2-4pm and Wednesdays 6-8pm, I work Fridays 2-4pm",
        "work",
        DaySet::FRIDAY,
        840,
        960,
    );
}

#[test]
fn refused_hours_for_classes_are_still_blocked() {
    for text in [
        "I'm not open to classes Tuesdays 6-8pm",
        "I'm not available for classes Tuesdays 6-8pm",
        "I'm not free after class Tuesdays 6-8pm",
    ] {
        assert_block(text, "Blocked time", DaySet::TUESDAY, 1080, 1200);
    }
}

#[test]
fn denied_activities_leave_the_slot_open() {
    for text in [
        "I won't be babysitting Tuesdays 6-8pm",
        "I won't be at the gym Tuesdays 6-8pm",
        "I won't be at band rehearsal Tuesdays 6-8pm",
        "On Tuesdays I won't be at the gym 6-8pm",
        "I don't have a book club Tuesdays 6-8pm",
        "I won't be able to attend choir Tuesdays 6-8pm",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn denied_obligations_leave_the_slot_open() {
    for text in [
        "I don't have to be at the gym Tuesdays 6-8pm",
        "I don't need to be at the office Tuesdays 6-8pm",
        "I don't have to be on campus Tuesdays 6-8pm",
        "I don't have to be in class Tuesdays 6-8pm",
        "I don't need to be available Tuesdays 6-8pm",
        "On Tuesdays I don't have to be at the gym 6-8pm",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn denied_presence_at_school_still_blocks_the_hours() {
    for text in [
        "I won't be at school Tuesdays 6-8pm",
        "I won't be in class Tuesdays 6-8pm",
        "I can't be there Tuesdays 6-8pm",
        "I can't be here Tuesdays 6-8pm",
        "I can't make it Tuesdays 6-8pm",
        "I won't be able to make it to campus Tuesdays 6-8pm",
        "I don't want to be on campus Tuesdays 6-8pm",
        "Please don't ever schedule classes Tuesdays 6-8pm",
        "I'm not supposed to be on campus Tuesdays 6-8pm",
        "I'm not supposed to have classes Tuesdays 6-8pm",
        "I can't really schedule anything Tuesdays 6-8pm",
        "I don't want to be stuck on campus Tuesdays 6-8pm",
        "I can't be in a seminar Tuesdays 6-8pm",
    ] {
        assert_block(text, "Blocked time", DaySet::TUESDAY, 1080, 1200);
    }
}

// Assert the exact blocks an exception leaves, and that no day off is added.
fn assert_blocks(text: &str, day: DaySet, hours: &[(i32, i32)]) {
    let base = existing_survey();
    for (text, expected) in [
        (text.to_string(), base.clone()),
        (format!("{text}, lunch"), with_lunch(&base)),
    ] {
        let draft = interpret(&text).unwrap();
        assert_eq!(draft.days_off, None, "{text}");
        let mut p = draft.applied(&base);
        let added = p.blocked_times.split_off(1);
        let found: Vec<_> = added.iter().map(|b| (b.start, b.end)).collect();
        assert_eq!(found, hours, "{text}");
        assert!(added.iter().all(|b| b.days == day), "{text}");
        assert_eq!(p, expected, "{text}");
    }
}

#[test]
fn an_exception_to_a_day_off_blocks_the_rest_of_the_day() {
    let (monday, friday) = (DaySet::MONDAY, DaySet::FRIDAY);
    for (text, day, start, end) in [
        ("No classes on Mondays except 2-4pm", monday, 840, 960),
        ("No classes on Mondays, except 2-4pm", monday, 840, 960),
        ("No classes on Mondays (except 2-4pm)", monday, 840, 960),
        ("No classes on Mondays besides 2-4pm", monday, 840, 960),
        ("No classes on Mondays apart from 2-4pm", monday, 840, 960),
        ("No classes on Fridays unless 10am-2pm", friday, 600, 840),
        ("No classes on Monday outside 9am-5pm", monday, 540, 1020),
        ("No classes on Monday other than 6-8pm", monday, 1080, 1200),
        ("No Mondays except between 10am and 2pm", monday, 600, 840),
        ("On Mondays no classes except 2-4pm", monday, 840, 960),
        ("On Mondays no classes outside 9am-5pm", monday, 540, 1020),
    ] {
        assert_blocks(text, day, &[(0, start), (end, 1440)]);
    }
    assert_blocks(
        "No classes on Mondays except 10am-12pm and 2-4pm",
        monday,
        &[(0, 600), (720, 840), (960, 1440)],
    );
}

#[test]
fn an_unreadable_exception_leaves_the_survey_alone() {
    for text in [
        "No classes on Mondays except 2:xx-4pm",
        "No classes on Mondays except 4pm-2pm",
        "No classes on Mondays except 10am-12pm and 4pm-2pm",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn a_reason_with_hours_keeps_the_whole_day_off() {
    let base = existing_survey();
    let mut expected = base.clone();
    expected.days_off_strength = PreferenceStrength::Required;
    for reason in ["since", "while", "as", "though", "because"] {
        let text = format!("No classes on Friday {reason} I work 9-5");
        let draft = interpret(&text).unwrap();
        assert_eq!(draft.days_off, Some(vec![DraftWeekday::Friday]), "{text}");
        assert_eq!(draft.blocked_times, None, "{text}");
        assert_eq!(draft.applied(&base), expected, "{text}");
    }
}

#[test]
fn a_whole_week_limit_after_a_weekday_limit_stays_global() {
    let base = existing_survey();
    let limit = |minutes| {
        Some(TimeLimit {
            minutes,
            strength: PreferenceStrength::Required,
        })
    };
    for (text, start, end) in [
        (
            "On Mondays, no classes before 10, done by 5 every day",
            None,
            limit(1020),
        ),
        (
            "On Mondays, start after 10, no classes after 6 any day",
            None,
            limit(1080),
        ),
        (
            "On Fridays, done by 3, no classes before 9 the rest of the week",
            limit(540),
            None,
        ),
        (
            "No classes on Mondays before 10 and done by 5 every day",
            None,
            limit(1020),
        ),
        (
            "On Mondays, start after 10 and done by 5 all week",
            None,
            limit(1020),
        ),
        (
            "On Mondays, start after 10, done by 5 each day",
            None,
            limit(1020),
        ),
        (
            "On Mondays, start after 10, done by 5 on other days",
            None,
            limit(1020),
        ),
        (
            "On Mondays, start after 10, done by 5 all days",
            None,
            limit(1020),
        ),
    ] {
        let mut expected = base.clone();
        expected.earliest_start = start.or(expected.earliest_start);
        expected.latest_end = end.or(expected.latest_end);
        assert_eq!(interpret(text).unwrap().applied(&base), expected, "{text}");
    }
}

#[test]
fn an_exception_to_open_time_blocks_only_the_named_hours() {
    for text in [
        "I'm free Mondays except 2-4pm",
        "I can take classes any time except Mondays 2-4pm",
        "On Mondays I'm available except 2-4pm",
        "I'm free on Mondays except 2-4pm",
        "Mondays are free except 2-4pm",
        "Mondays are free, except 2-4pm",
    ] {
        assert_block(text, "Blocked time", DaySet::MONDAY, 840, 960);
    }
}

#[test]
fn every_range_after_an_exception_is_kept() {
    let monday = DaySet::MONDAY;
    assert_day_blocks(
        "I have nothing on Mondays except work 2-4pm and choir 6-8pm",
        &[("work", monday, 840, 960), ("choir", monday, 1080, 1200)],
    );
    assert_day_blocks(
        "I'm free Mondays except 2-4pm and 6-8pm",
        &[
            ("Blocked time", monday, 840, 960),
            ("Blocked time", monday, 1080, 1200),
        ],
    );
}

#[test]
fn every_range_after_an_exception_to_a_free_weekday_is_kept() {
    let monday = DaySet::MONDAY;
    for text in [
        "I'm free on Mondays except 2-4pm and 6-8pm",
        "Mondays are free except 2-4pm and 6-8pm",
    ] {
        assert_day_blocks(
            text,
            &[
                ("Blocked time", monday, 840, 960),
                ("Blocked time", monday, 1080, 1200),
            ],
        );
    }
    for text in [
        "I'm free on Mondays except work 2-4pm and choir 6-8pm",
        "Mondays are free except work 2-4pm and choir 6-8pm",
        "On Mondays I have nothing except work 2-4pm and choir 6-8pm",
    ] {
        assert_day_blocks(
            text,
            &[("work", monday, 840, 960), ("choir", monday, 1080, 1200)],
        );
    }
    assert_day_blocks(
        "Mondays are free except work 2-4pm",
        &[("work", monday, 840, 960)],
    );
    assert_day_blocks(
        "I'm free on Mondays except 2-4pm and work 6-8pm on Tuesdays",
        &[
            ("Blocked time", monday, 840, 960),
            ("work", DaySet::TUESDAY, 1080, 1200),
        ],
    );
}

#[test]
fn every_class_range_after_an_exception_stays_open() {
    for text in [
        "No classes on Mondays except math 2-4pm and physics 5-6pm",
        "No classes on Mondays except 2-4pm and physics 5-6pm",
        "No classes on Mondays except math 2-4pm, my physics lab 5-6pm",
        "On Mondays no classes except math 2-4pm and physics 5-6pm",
    ] {
        assert_blocks(text, DaySet::MONDAY, &[(0, 840), (960, 1020), (1080, 1440)]);
    }
    for text in [
        "No classes on Mondays except math 2-4pm and work 5-6pm",
        "No classes on Mondays except math 2-4pm and I work 5-6pm",
        "No classes on Mondays except math 2-4pm and no labs 5-6pm",
        "No classes on Mondays except 2-4pm and 6-8pm on Tuesdays",
    ] {
        assert_blocks(text, DaySet::MONDAY, &[(0, 840), (960, 1440)]);
    }
    assert_block(
        "No classes on Mondays except work 2-4pm and math 5-6pm",
        "work",
        DaySet::MONDAY,
        840,
        960,
    );
}

#[test]
fn all_day_does_not_make_a_weekday_limit_global() {
    assert_unchanged("On Mondays, start after 10, no classes after 5 all day");
}

#[test]
fn a_commitment_after_an_exception_blocks_only_its_hours() {
    for (text, label) in [
        ("I have nothing on Mondays except work 6-8pm", "work"),
        ("Nothing on Mondays except choir 6-8pm", "choir"),
        ("Nothing on Mondays except for choir 6-8pm", "choir"),
        ("I have no classes on Mondays except I work 6-8pm", "work"),
        ("No classes on Mondays except work 6-8pm", "work"),
        (
            "No classes on Mondays except when I have choir 6-8pm",
            "choir",
        ),
        ("I'm free Mondays except my shift 6-8pm", "shift"),
        ("No classes on Mondays except open gym 6-8pm", "open gym"),
    ] {
        assert_block(text, label, DaySet::MONDAY, 1080, 1200);
    }
}

#[test]
fn common_commitments_after_an_exception_block_only_their_hours() {
    for (words, label) in [
        ("co-op", "co-op"),
        ("my co-op", "co-op"),
        ("internship", "internship"),
        ("my shifts", "shifts"),
        ("my meetings", "meetings"),
        ("research", "research"),
        ("soccer", "soccer"),
        ("volleyball", "volleyball"),
        ("therapy", "therapy"),
        ("church", "church"),
        ("I'm busy", "busy"),
        ("I have no time", "Blocked time"),
        ("appointments", "appointments"),
        ("family dinner", "family dinner"),
        ("tutoring math", "tutoring math"),
        ("my lab job", "lab job"),
        ("sports medicine club", "sports medicine club"),
        ("robotics club", "robotics club"),
        ("family business", "family business"),
    ] {
        for (hours, start, end) in [("9-5", 540, 1020), ("2-4pm", 840, 960)] {
            for lead in [
                "No classes on Mondays except",
                "On Mondays no classes except",
            ] {
                let text = format!("{lead} {words} {hours}");
                assert_block(&text, label, DaySet::MONDAY, start, end);
            }
        }
    }
}

#[test]
fn unfamiliar_words_after_a_class_exception_change_nothing() {
    for text in [
        "No classes on Mondays except pottery 2-4pm",
        "No classes on Mondays except maybe pottery 2-4pm",
        "No classes on Mondays unless grandma visits 2-4pm",
        "On Mondays no classes except pottery 2-4pm",
        "No classes on Mondays except church music 2-4pm",
        "No classes on Mondays except dance performance 2-4pm",
    ] {
        assert_unchanged(text);
    }
}

#[test]
fn unfamiliar_words_after_a_readable_exception_keep_the_day() {
    let hours = [(0, 840), (960, 1440)];
    for text in [
        "No classes on Mondays except math 2-4pm and pottery 5-6pm",
        "No classes on Mondays except 2-4pm, my commute is 5-6pm",
        "No classes on Mondays except 2-4pm and keep 12-1pm free",
    ] {
        assert_blocks(text, DaySet::MONDAY, &hours);
    }
    let draft =
        interpret("No classes on Mondays except 2-4pm and dog walking 5-6pm, Fridays off").unwrap();
    assert_eq!(draft.days_off, Some(vec![DraftWeekday::Friday]));
    assert_eq!(draft.blocked_times.map(|blocks| blocks.len()), Some(2));
}

#[test]
fn a_request_for_a_free_day_keeps_its_exception() {
    for text in [
        "I don't want classes on Mondays except 2-4pm",
        "I can't take classes on Mondays except 2-4pm",
        "I don't want any classes on Mondays, except 2-4pm",
        "Keep Mondays free except 2-4pm",
        "I want Mondays off except 2-4pm",
        "Keep Mondays free, except 2-4pm",
        "Keep Mondays completely free except 2-4pm",
        "Don't forget to keep Mondays free except 2-4pm",
    ] {
        assert_blocks(text, DaySet::MONDAY, &[(0, 840), (960, 1440)]);
    }
    for text in [
        "I don't want Mondays free except 2-4pm",
        "I don't want Mondays off except 2-4pm",
        "I don't need Mondays off except 2-4pm",
        "Please don't leave Mondays free except 2-4pm",
        "I don't have to keep Mondays free except 2-4pm",
        "I don't want Mondays off, except 2-4pm",
        "I don't have to keep Mondays completely free except 2-4pm",
        "There is no need to keep Mondays free except 2-4pm",
        "I don't want free Mondays except 2-4pm",
        "I don't want Mondays off",
        "I don't have to keep Mondays free",
    ] {
        assert_unchanged(text);
    }
    // A denial in an earlier clause does not reach the request.
    let draft = interpret("I don't like mornings so keep Mondays free except 2-4pm").unwrap();
    assert_eq!(draft.blocked_times.map(|blocks| blocks.len()), Some(2));
    assert_unchanged("I don't have to take classes on Mondays except 2-4pm");
}

#[test]
fn an_exception_to_the_students_own_free_time_blocks_only_its_hours() {
    for text in [
        "I'm usually free Mondays except 2-4pm",
        "I'm always free Mondays except 2-4pm",
        "We're free Mondays except 2-4pm",
        "My schedule is free Mondays except 2-4pm",
        "I have nothing on Mondays except 2-4pm",
        "On Mondays I have nothing except 2-4pm",
        "Mondays are clear, except 2-4pm",
        "I'm clear Mondays except 2-4pm",
        "I'm free Mondays except I can't do 2-4pm",
    ] {
        assert_block(text, "Blocked time", DaySet::MONDAY, 840, 960);
    }
}

#[test]
fn an_exception_for_classes_still_blocks_the_rest_of_the_day() {
    for text in [
        "No classes on Mondays except for a class 2-4pm",
        "No classes on Mondays except my chemistry lab 2-4pm",
        "No classes on Mondays except I can do 2-4pm",
        "No classes on Mondays except after work 2-4pm",
        "No classes on Mondays unless it's 2-4pm",
        "No classes on Mondays except math 2-4pm",
        "No classes on Mondays except chemistry 2-4pm",
        "No classes on Mondays except calculus 2-4pm",
        "No classes on Mondays except online 2-4pm",
        "No classes on Mondays except ideally 2-4pm",
        "No classes on Mondays except I'm okay with 2-4pm",
        "No classes on Mondays except I'm fine with 2-4pm",
        "No classes on Mondays unless they start between 2-4pm",
        "No classes on Mondays unless it fits 2-4pm",
        "No classes on Mondays unless required 2-4pm",
        "No classes on Mondays unless it works 2-4pm",
        "No classes on Mondays except that works 2-4pm",
        "No classes on Mondays except I have time 2-4pm",
        "No classes on Mondays except I have some free time 2-4pm",
        "No classes on Mondays except after my shift 2-4pm",
        "No classes on Mondays except church history 2-4pm",
        "No classes on Mondays except sports analytics 2-4pm",
        "No classes on Mondays except sports marketing 2-4pm",
        "No classes on Mondays except sports psychology 2-4pm",
        "No classes on Mondays except family law 2-4pm",
        "No classes on Mondays except research design 2-4pm",
        "No classes on Mondays except research ethics 2-4pm",
        "No classes on Mondays except game programming 2-4pm",
        "No classes on Mondays except game art 2-4pm",
        "No classes on Mondays except dance history 2-4pm",
        "No classes on Mondays except CS 2500 2-4pm",
        "No classes on Mondays except church law 2-4pm",
        "No classes on Mondays except game animation 2-4pm",
        "No classes on Mondays except sports analytics 101 2-4pm",
        "No classes on Mondays except family law i 2-4pm",
        "No classes on Mondays except family business management 2-4pm",
        "No classes on Mondays except sports analytics and family law 2-4pm",
        "On Mondays no classes except sports analytics and family law 2-4pm",
        "On Mondays no classes except math 2-4pm",
        "I want nothing on Mondays except 2-4pm",
        "I'm not free Mondays except 2-4pm",
        "I'd like my schedule to be free Mondays except 2-4pm",
    ] {
        assert_blocks(text, DaySet::MONDAY, &[(0, 840), (960, 1440)]);
    }
}

#[test]
fn an_exception_for_early_classes_still_blocks_the_rest_of_the_day() {
    assert_blocks(
        "No classes on Mondays except early ones 8-10am",
        DaySet::MONDAY,
        &[(0, 480), (600, 1440)],
    );
}

#[test]
fn free_hours_on_a_weekday_stay_open() {
    for text in [
        "I'm free Mondays 2-4pm",
        "I'm usually free Mondays 2-4pm",
        "We're free Mondays from 2pm to 4pm",
        "I have nothing on Mondays 2-4pm",
        "I'm clear Mondays 2-4pm",
    ] {
        assert_unchanged(text);
    }
}
