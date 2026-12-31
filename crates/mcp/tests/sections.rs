// SPDX-License-Identifier: AGPL-3.0-only
//! Exercise the section shape independently of the current enrollment snapshot.

use serde_json::json;
use term_organize_mcp::present::section_json;
use termorganize_core::model::{seat_wait_label, CourseSection};

#[test]
fn numeric_availability_matches_the_app_for_queues_overbooking_and_unknown_capacity() {
    for (remaining, capacity, waiting, limit, open, label) in [
        (3, 15, 0, 0, 3, "3 of 15 open"),
        (1, 0, 0, 0, 1, "1 seat"),
        (4, 0, 0, 0, 4, "4 seats"),
        (0, 0, 0, 0, 0, "Full · 0 seats"),
        (-2, 15, 0, 0, 0, "Full · 0 of 15 open"),
        (2, 15, 0, 10, 2, "2 of 15 open · Waitlist 0/10"),
        (2, 15, 3, 10, 0, "0 of 15 open · Waitlist 3/10"),
        (1, 0, 2, 0, 0, "0 seats · Waitlist 2"),
        (0, 15, 5, 5, 0, "Full · 0 of 15 open · Waitlist 5/5"),
    ] {
        let section: CourseSection = serde_json::from_value(json!({
            "subject":"TEST","number":"1000","crn":"00001",
            "seatsRemaining":remaining, "seatCapacity":capacity,
            "waitlistCount":waiting, "waitlistCapacity":limit
        }))
        .unwrap();
        let row = section_json(&section);
        assert_eq!(seat_wait_label(&section), label);
        assert_eq!(row["seats_remaining"], open, "{label}");
        assert_eq!(row["seat_capacity"], capacity);
        assert_eq!(row["waitlist_count"], waiting);
        assert_eq!(row["waitlist_capacity"], limit);
        assert_eq!(row["instructors"], json!([]));
        assert_eq!(row["times"], "Times TBA");
        assert_eq!(row["location"], "Location TBA");
    }
}

#[test]
fn instructor_addresses_are_checked_individually_including_display_text() {
    let section: CourseSection = serde_json::from_value(json!({
        "subject":"TEST", "number":"1000", "crn":"00002", "campus":"Online",
        "instructors":[
            {"name":"Example, Faculty", "email":"outside@example.org，one+tag@NEU.EDU\u{a0}two@Northeastern.edu;sub@mail.neu.edu"},
            {"name":"Instructor outside@example.org", "email":"other@husky.neu.edu"},
            {"name":"Staff", "email":"a@neu.edu. b@northea\u{17f}tern.edu c@neu.edu.invalid d@neu．edu"},
            {"name":"TBA", "email":"f@neu.edu\u{200b} g@elsewhere.test@neu.edu"},
            {"name":"Guest"}
        ]
    })).unwrap();
    let row = section_json(&section);
    let instructors = row["instructors"].as_array().unwrap();
    assert_eq!(instructors.len(), 5);
    assert_eq!(instructors[0]["name"], "Faculty Example");
    assert_eq!(
        instructors[0]["email"],
        "one+tag@NEU.EDU two@Northeastern.edu"
    );
    assert_eq!(
        instructors[1]["name"].as_str().unwrap().trim(),
        "Instructor"
    );
    for other in &instructors[1..] {
        assert!(other.get("email").is_none());
    }
    assert_eq!(row["times"], "Asynchronous / online");
    assert_eq!(row["location"], "Online");
    assert_eq!(row["waitlist_count"], 0);
    assert_eq!(row["waitlist_capacity"], 0);
}

#[test]
fn weekly_meetings_preserve_day_letters_times_and_location_order() {
    let section: CourseSection = serde_json::from_value(json!({
        "subject":"TEST", "number":"1000", "crn":"00003",
        "meetings":[
            {"days":4, "start":690, "end":720, "buildingCode":"AA", "room":"105"},
            {"days":16, "start":720, "end":785, "building":"Lab"},
            {"days":2, "start":750, "end":830, "kind":"Final Exam"},
            {"days":8}
        ]
    }))
    .unwrap();
    let row = section_json(&section);
    assert_eq!(row["days"], "TR");
    assert_eq!(row["times"], "11:30 AM to 12:00 PM; 12:00 PM to 1:05 PM");
    assert_eq!(row["location"], "AA 105; Lab");
}
