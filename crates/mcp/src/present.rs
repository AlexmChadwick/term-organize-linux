// SPDX-License-Identifier: AGPL-3.0-only
//! JSON shapes shared by the catalog tools. Instructor addresses go through
//! the core Northeastern filter before they leave the process.

use serde_json::{json, Value};
use termorganize_core::email::{redact_instructor_name, retain_northeastern_addresses};
use termorganize_core::model::{
    course_cps_only, credit_number, display_name, label_minutes, Course, CourseSection, Instructor,
};

pub fn credits_text(min: f64, max: f64) -> String {
    if (min - max).abs() < 1e-9 {
        credit_number(min)
    } else {
        format!("{} to {}", credit_number(min), credit_number(max))
    }
}

pub fn course_json(course: &Course, sections: &[CourseSection]) -> Value {
    json!({
        "subject": course.subject,
        "number": course.number,
        "title": course.title,
        "credits": credits_text(course.min_credits, course.max_credits),
        "min_credits": course.min_credits,
        "max_credits": course.max_credits,
        "credit_low": course.min_credits,
        "credit_high": course.max_credits,
        "chosen_credits": course.default_credits(),
        "attributes": course.attributes,
        "cps_only": json_flag(course_cps_only(sections.iter().map(|section| section.cps_only()))),
    })
}

fn json_flag(flag: Option<bool>) -> Value {
    match flag {
        Some(value) => Value::Bool(value),
        None => Value::Null,
    }
}

pub fn kept_email(field: &str) -> Option<String> {
    retain_northeastern_addresses(field)
}

pub fn instructor_json(instructor: &Instructor) -> Value {
    // Redact before reordering "Last, First" so a comma inside an address stays intact.
    let name = if instructor.name.contains('@') {
        display_name(&redact_instructor_name(&instructor.name))
    } else {
        instructor.display_name()
    };
    let mut value = json!({ "name": name });
    if let Some(email) = instructor.email.as_deref().and_then(kept_email) {
        value["email"] = json!(email);
    }
    value
}

pub fn times_label(section: &CourseSection) -> String {
    let weekly = section.weekly_meetings();
    if weekly.is_empty() {
        return if section.is_online() {
            "Asynchronous / online".into()
        } else {
            "Times TBA".into()
        };
    }
    weekly
        .iter()
        .map(|meeting| match (meeting.start, meeting.end) {
            (Some(start), Some(end)) => format!(
                "{} to {}",
                label_minutes(start, true),
                label_minutes(end, true)
            ),
            _ => "Time TBA".into(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn location_label(section: &CourseSection) -> String {
    let weekly = section.weekly_meetings();
    if weekly.is_empty() {
        return if section.is_online() {
            "Online".into()
        } else {
            "Location TBA".into()
        };
    }
    weekly
        .iter()
        .map(|meeting| meeting.location_label())
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn section_json(section: &CourseSection) -> Value {
    let instructors = section
        .instructors
        .as_ref()
        .map(|list| list.iter().map(instructor_json).collect::<Vec<_>>())
        .unwrap_or_default();
    let open = section.is_open();
    let mut value = json!({
        "crn": section.crn,
        "section": section.section_number,
        "days": section.meeting_days().compact_label(),
        "times": times_label(section),
        "location": location_label(section),
        "instructors": instructors,
        "open": open,
        "seats_remaining": section.open_seats(),
        "seat_capacity": section.seat_capacity,
        "waitlist_count": section.waitlist_count,
        "waitlist_capacity": section.waitlist_capacity,
        "cps_only": json_flag(section.cps_only()),
    });
    // Swift exposes raw Banner counts separately from availability.
    if section.seat_capacity > 0 || section.seats_remaining > 0 {
        value["seats"] = json!({
            "remaining": section.seats_remaining,
            "capacity": section.seat_capacity,
            "open": open,
            "waitlist_count": section.waitlist_count,
            "waitlist_capacity": section.waitlist_capacity,
        });
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use termorganize_core::banner::enrollment_restrictions;

    #[test]
    fn cps_flags_distinguish_an_empty_restrictions_fragment_from_an_error() {
        let course: Course = serde_json::from_value(json!({
            "subject": "CS", "number": "1000", "title": "Seminar"
        }))
        .unwrap();
        let section = |crn: &str, html: &str| -> CourseSection {
            serde_json::from_value(json!({
                "subject": "CS", "number": "1000", "crn": crn,
                "restrictions": enrollment_restrictions(html)
            }))
            .unwrap()
        };
        let cps = section(
            "10001",
            "<p>Must be enrolled in one of the following Colleges:</p><p>CPS</p>",
        );
        assert_eq!(section_json(&cps)["cps_only"], true);
        for (html, expected) in [
            (
                r#"<section aria-labelledby="restrictions"></section>"#,
                json!(false),
            ),
            ("<html><h1>Request failed</h1></html>", Value::Null),
        ] {
            let other = section("10002", html);
            assert_eq!(section_json(&other)["cps_only"], expected);
            let course = course_json(&course, &[cps.clone(), other]);
            assert_eq!(course["cps_only"], expected);
        }
    }

    #[test]
    fn section_json_reports_open_seats_and_the_waitlist() {
        let section: CourseSection = serde_json::from_value(json!({
            "crn": "39766", "subject": "INAM", "number": "1925",
            "seatCapacity": 15, "seatsRemaining": 3,
            "waitlistCapacity": 10, "waitlistCount": 7,
        }))
        .unwrap();
        let out = section_json(&section);
        assert_eq!(out["open"], false);
        assert_eq!(out["seats_remaining"], 0);
        assert_eq!(out["waitlist_count"], 7);
        assert_eq!(out["waitlist_capacity"], 10);
        assert_eq!(
            out["seats"],
            json!({
                "remaining": 3, "capacity": 15, "open": false,
                "waitlist_count": 7, "waitlist_capacity": 10,
            })
        );
        let open: CourseSection = serde_json::from_value(json!({
            "crn": "1", "subject": "CS", "number": "1", "seatsRemaining": 3,
        }))
        .unwrap();
        let out = section_json(&open);
        assert_eq!(out["open"], true);
        assert_eq!(out["seats"]["open"], true);
        assert_eq!(out["seats_remaining"], 3);
        assert_eq!(out["waitlist_count"], 0);
        assert_eq!(out["waitlist_capacity"], 0);

        for (seats, count, capacity) in [(0, 0, 10), (3, 1, 0)] {
            let out = section_json(&CourseSection {
                seats_remaining: seats,
                waitlist_count: count,
                waitlist_capacity: capacity,
                ..open.clone()
            });
            if seats == 0 {
                assert!(out.get("seats").is_none());
            } else {
                assert_eq!(out["seats"]["open"], false);
            }
            assert_eq!(out["open"], false);
            assert_eq!(out["seats_remaining"], 0);
            assert_eq!(out["waitlist_count"], count);
            assert_eq!(out["waitlist_capacity"], capacity);
        }
    }

    #[test]
    fn section_json_includes_seats_for_a_full_section_without_a_waitlist() {
        let full: CourseSection = serde_json::from_value(json!({
            "crn": "1", "subject": "CS", "number": "1",
            "seatCapacity": 30, "seatsRemaining": 0,
        }))
        .unwrap();
        assert_eq!(
            section_json(&full)["seats"],
            json!({
                "capacity": 30, "remaining": 0, "open": false,
                "waitlist_count": 0, "waitlist_capacity": 0,
            })
        );
    }

    #[test]
    fn instructor_output_scrubs_names_and_omits_disallowed_email_fields() {
        let mut instructor = Instructor {
            name: "Example, Faculty private@example.org".into(),
            primary: true,
            email: Some("personal@example.org; alias@husky.neu.edu".into()),
        };
        assert_eq!(
            instructor_json(&instructor),
            json!({"name": "Faculty Example"})
        );
        instructor.email = Some(
            "faculty@NEU.EDU, private@example.org; second@northeastern.edu bad@neu.edu.example"
                .into(),
        );
        assert_eq!(
            instructor_json(&instructor),
            json!({"name": "Faculty Example", "email": "faculty@NEU.EDU second@northeastern.edu"})
        );
    }

    #[test]
    fn section_json_redacts_quoted_addresses_before_formatting_names() {
        let section: CourseSection = serde_json::from_value(json!({
            "crn": "1", "subject": "CS", "number": "1",
            "instructors": [
                {"name": r#"Ada "private box"@example.org"#},
                {"name": r#"Lee "private, box"@example.org"#, "email": "faculty@neu.edu"}
            ]
        }))
        .unwrap();
        let out = section_json(&section);
        assert_eq!(
            out["instructors"],
            json!([{"name": "Ada"}, {"name": "Lee", "email": "faculty@neu.edu"}])
        );
        let wire = out.to_string();
        assert!(!wire.contains("private"));
        assert!(!wire.contains("example.org"));
    }

    #[test]
    fn section_json_suppresses_only_the_name_when_cleanup_extends_a_domain() {
        let section: CourseSection = serde_json::from_value(json!({
            "crn": "1", "subject": "CS", "number": "1",
            "instructors": [{
                "name": "Ada work@neu.edu private@example.org .org",
                "email": "faculty@northeastern.edu"
            }]
        }))
        .unwrap();
        assert_eq!(
            section_json(&section)["instructors"],
            json!([{"name": "", "email": "faculty@northeastern.edu"}])
        );
    }

    #[test]
    fn section_json_suppresses_a_name_with_only_whitespace_before_the_at_sign() {
        let section: CourseSection = serde_json::from_value(json!({
            "crn": "1", "subject": "CS", "number": "1",
            "instructors": [{"name": "Ada,\u{00a0}@neu.edu", "email": "faculty@neu.edu"}]
        }))
        .unwrap();
        assert_eq!(
            section_json(&section)["instructors"],
            json!([{"name": "", "email": "faculty@neu.edu"}])
        );
    }

    #[test]
    fn instructor_output_suppresses_names_with_unverified_addresses() {
        let mut instructor = Instructor {
            name: r#"Ada work@neu.edu "private box"@[192.0.2.1]"#.into(),
            primary: true,
            email: Some("work@neu.edu".into()),
        };
        assert_eq!(
            instructor_json(&instructor),
            json!({"name": "", "email": "work@neu.edu"})
        );
        instructor.name = "Ada work@neu.edu".into();
        assert_eq!(instructor_json(&instructor)["name"], "Ada work@neu.edu");
    }

    #[test]
    fn mixed_address_field_keeps_only_northeastern() {
        let kept = kept_email("person@gmail.com faculty@northeastern.edu other@kent.edu").unwrap();
        assert_eq!(kept, "faculty@northeastern.edu");
        assert!(kept_email("person@gmail.com").is_none());
        assert!(kept_email("lab@mail.neu.edu").is_none());
        assert!(kept_email("albanese.d@husky.neu.edu").is_none());
        assert!(kept_email("viola@ccs.neu.edu").is_none());
    }
}
