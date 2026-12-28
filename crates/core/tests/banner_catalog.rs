//! Synthetic Banner responses and Swift catalog payloads. No network or disk cache needed.

use serde_json::json;
use std::collections::HashMap;
use termorganize_core::catalog::{self, BannerSection};
use termorganize_core::{archive, html, Course, Term, TermCatalog};

fn section(crn: &str, hours: Option<f64>, low: Option<f64>, high: Option<f64>) -> BannerSection {
    serde_json::from_value(json!({
        "subject": "CS", "courseNumber": "8982", "courseReferenceNumber": crn,
        "creditHours": hours, "creditHourLow": low, "creditHourHigh": high
    }))
    .unwrap()
}

fn credits(course: &Course) -> (f64, f64, Option<f64>) {
    (course.min_credits, course.max_credits, course.credit_hours)
}

fn catalog_for(code: &str, fresh: &[BannerSection]) -> TermCatalog {
    catalog::merge(
        None,
        fresh,
        Term {
            code: code.into(),
            banner_description: String::new(),
        },
        None,
        None,
        None,
        &HashMap::new(),
        1.0,
    )
}

#[test]
fn named_numeric_and_malformed_references_follow_html_text() {
    assert_eq!(
        html::decode_entities("&Egrave;&aacute;&Iacute;&oacute;&uacute;&ntilde;&ccedil;&uuml;&ouml;&auml;&TRADE;&deg;&times;&frac12;"),
        "èáíóúñçüöä™°×½"
    );
    assert_eq!(
        html::decode_entities("&#x1F600;&#X27;&#39;&AMP;lt;"),
        "😀''&lt;"
    );
    assert_eq!(
        html::decode_entities("&#000000065; &#0000000065;"),
        "A &#0000000065;"
    );
    let invalid = "AT&T &bogus; &#x; &#xD800; &#1114112; &amp";
    assert_eq!(html::decode_entities(invalid), invalid);
    assert_eq!(
        html::plain_text("<p>&amp;ntilde;&#160; x<br> &amp;amp; </p>"),
        "ñ x\n&"
    );
}

#[test]
fn only_titles_and_faculty_names_get_a_second_pass_in_json() {
    let row: BannerSection = serde_json::from_value(json!({
        "subject": "CS", "courseNumber": "8982", "courseReferenceNumber": "12345",
        "courseTitle": "A &amp;amp; B &amp;amp;lt;",
        "scheduleTypeDescription": "A &amp;amp; B", "campusDescription": "&amp;lt;",
        "instructionalMethodDescription": "&amp;gt;",
        "sectionAttributes": [{"code": "ABC", "description": "&nbsp;A &amp;lt;&nbsp;"}],
        "meetingsFaculty": [{
            "meetingTime": {"buildingDescription": "&nbsp;&amp;lt;", "meetingTypeDescription": "&amp;gt;"},
            "faculty": [{"displayName": "&amp;nbsp;"}, {"displayName": "&nbsp;A &amp;amp; B&nbsp;"}]
        }]
    })).unwrap();
    let catalog = catalog_for("202710", &[row]);
    let s = &catalog.sections[0];
    assert_eq!(s.title, "A & B &lt;");
    assert_eq!(catalog.courses[0].title, s.title);
    assert_eq!(s.class_type, "A &amp; B");
    assert_eq!(s.campus, "&lt;");
    assert_eq!(s.instruction_method.as_deref(), Some("&gt;"));
    assert_eq!(catalog.attributes[0].name, "A &lt;");
    assert_eq!(s.meetings[0].building.as_deref(), Some("&lt;"));
    assert_eq!(s.meetings[0].kind, "&gt;");
    let faculty = s.instructors.as_ref().unwrap();
    assert_eq!(faculty.len(), 1);
    assert_eq!(faculty[0].name, "A & B");
}

#[test]
fn swift_and_legacy_linux_catalog_keys_preserve_zero_and_cross_lists() {
    for (default, low, high, links) in [
        ("defaultCredits", "creditLow", "creditHigh", "crossListCRNs"),
        (
            "creditHours",
            "creditHourLow",
            "creditHourHigh",
            "crossListCrns",
        ),
    ] {
        let data = json!({
            "version": 1, "term": {"code": "202710", "bannerDescription": "Fall"},
            "subjects": [], "attributes": [], "campuses": [],
            "courses": [{"subject": "CS", "number": "8982", "title": "Readings",
                         "minCredits": 0, "maxCredits": 8, (default): 0}],
            "sections": [{"crn": "10001", "subject": "CS", "number": "8982",
                          (low): 0, (high): 8, "creditHours": null, "creditHourIndicator": "TO",
                          (links): ["10002"]}]
        });
        let catalog = archive::decode(data.to_string().as_bytes()).unwrap();
        assert_eq!(credits(&catalog.courses[0]), (0.0, 8.0, Some(0.0)));
        let s = &catalog.sections[0];
        assert_eq!(
            (s.credit_hour_low, s.credit_hour_high, s.credit_hours),
            (Some(0.0), Some(8.0), None)
        );
        assert_eq!(s.cross_list_crns, ["10002"]);
        let encoded: serde_json::Value =
            serde_json::from_slice(&archive::encode(&catalog).unwrap()).unwrap();
        assert_eq!(encoded["courses"][0]["defaultCredits"], 0.0);
        let saved = &encoded["sections"][0];
        assert_eq!(saved["creditLow"], 0.0);
        assert_eq!(saved["creditHigh"], 8.0);
        assert_eq!(saved["creditHourIndicator"], "TO");
        assert_eq!(saved["crossListCRNs"], json!(["10002"]));
    }
}

#[test]
fn all_sections_widen_the_range_and_the_first_non_null_default_wins() {
    let cases = [
        (section("1", None, None, None), (0.0, 0.0, None)),
        (section("2", Some(0.0), None, None), (0.0, 0.0, Some(0.0))),
        (section("3", None, None, Some(5.0)), (0.0, 5.0, None)),
        (
            section("4", Some(4.0), Some(0.0), None),
            (0.0, 0.0, Some(4.0)),
        ),
        (
            section("5", Some(3.0), None, Some(6.0)),
            (3.0, 6.0, Some(3.0)),
        ),
    ];
    for (row, expected) in cases {
        let (courses, _) = catalog::stub_courses(&[row]);
        assert_eq!(credits(&courses[0]), expected);
    }
    let mut rows = vec![
        section("1", None, Some(2.0), Some(5.0)),
        section("2", Some(0.0), None, None),
        section("3", Some(8.0), None, None),
    ];
    assert_eq!(
        credits(&catalog::stub_courses(&rows).0[0]),
        (0.0, 8.0, Some(0.0))
    );
    rows.reverse();
    assert_eq!(
        credits(&catalog::stub_courses(&rows).0[0]),
        (0.0, 8.0, Some(8.0))
    );
    assert_eq!(
        credits(&catalog::stub_courses(&rows[..2]).0[0]),
        (0.0, 8.0, Some(8.0))
    );
}

#[test]
fn refreshed_course_replaces_stale_credit_defaults_but_keeps_rich_details() {
    let mut old = catalog_for("202710", &[section("1", Some(4.0), Some(1.0), Some(8.0))]);
    old.courses[0].description = "Cached details".into();
    let key = old.courses[0].key();
    let knowledge = HashMap::from([(key.clone(), old.courses[0].clone())]);
    for hours in [None, Some(0.0), Some(4.0)] {
        let fresh = [section("1", hours, Some(0.0), Some(3.0))];
        let mut single = old.clone();
        assert!(catalog::apply_course_refresh(
            &mut single,
            &key,
            &fresh,
            2.0
        ));
        let merge = |previous| {
            catalog::merge(
                previous,
                &fresh,
                old.term.clone(),
                None,
                None,
                None,
                &knowledge,
                2.0,
            )
        };
        for catalog in [merge(Some(&old)), merge(None), single] {
            let course = &catalog.courses[0];
            assert_eq!(credits(course), (0.0, 3.0, hours));
            assert_eq!(course.description, "Cached details");
            assert_eq!(catalog.sections[0].credit_hours, hours);
            assert_eq!(catalog.sections_updated_at, 2.0);
        }
    }
}

#[test]
fn reading_a_mislabeled_cache_does_not_switch_to_the_wrong_term() {
    let dir = std::env::temp_dir().join(format!("catalog-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let mut data = b" \n\t".to_vec();
    data.extend(archive::encode(&catalog_for("202710", &[])).unwrap());
    let wrong = dir.join(archive::file_name("202730"));
    std::fs::write(&wrong, data).unwrap();
    assert!(archive::read(&wrong).is_err());
    let right = dir.join(archive::file_name("202710"));
    std::fs::rename(wrong, &right).unwrap();
    assert_eq!(archive::read(&right).unwrap().term.code, "202710");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn term_switches_never_reuse_crn_details_or_metadata_from_the_previous_term() {
    let mut row = section("10001", Some(4.0), None, None);
    let mut fall = catalog_for("202710", std::slice::from_ref(&row));
    fall.sections[0].description = Some("Fall only".into());
    fall.sections[0].restrictions = Some(vec![]);
    fall.courses[0].description = "Known course".into();
    fall.subjects.push(termorganize_core::Subject {
        code: "CS".into(),
        name: "Science".into(),
    });
    let key = fall.courses[0].key();
    let knowledge = HashMap::from([(key.clone(), fall.courses[0].clone())]);
    row.term = Some("202730".to_string());
    row.credit_hours = Some(0.0);
    let spring = catalog::merge(
        Some(&fall),
        std::slice::from_ref(&row),
        Term {
            code: "202730".into(),
            banner_description: "Spring".into(),
        },
        None,
        None,
        None,
        &knowledge,
        2.0,
    );
    assert!(spring.subjects.is_empty());
    assert_eq!(spring.generated_at, 2.0);
    assert_eq!(spring.sections[0].description, None);
    assert_eq!(spring.sections[0].restrictions, None);
    assert_eq!(spring.courses[0].description, "Known course");
    assert_eq!(credits(&spring.courses[0]), (0.0, 0.0, Some(0.0)));
    assert!(!catalog::apply_course_refresh(&mut fall, &key, &[row], 3.0));
    assert_eq!(fall.sections_updated_at, 1.0);
    assert_eq!(fall.sections[0].credit_hours, Some(4.0));
}
