use super::*;
use serde_json::{json, Value};

fn catalog(courses: Value, sections: Value) -> CatalogIndex {
    CatalogIndex::build(
        serde_json::from_value(json!({
            "version": 1,
            "term": {"code": "202730", "bannerDescription": "Spring 2027"},
            "subjects": [{"code": "CS", "name": "Computer Science"}],
            "courses": courses, "sections": sections, "attributes": [], "campuses": []
        }))
        .unwrap(),
    )
}

fn find(index: &CatalogIndex, text: &str) -> SearchResponse {
    search(
        &SearchQuery {
            text: text.into(),
            ..Default::default()
        },
        index,
    )
}

#[test]
fn shorthand_respects_whole_words_subjects_and_code_prefixes() {
    let subjects = HashSet::from(["CHEM".into()]);
    assert_eq!(
        expand_aliases("chem orgo organic poli polisci", &subjects),
        "chem organic chemistry organic political political science"
    );
    let index = catalog(
        json!([
            {"subject":"CS", "number":"1200", "title":"Political Economy"},
            {"subject":"CS", "number":"2100", "title":"Program Design and Implementation 1"}
        ]),
        json!([]),
    );
    for text in ["poli", "cs1", "CS 12"] {
        let results = find(&index, text).results;
        assert_eq!(results.len(), 1, "{text}");
        assert_eq!(results[0].course.number, "1200");
    }
    assert!(find(&index, "polisci").results.is_empty());
    assert_eq!(find(&index, "compsci").subjects[0].code, "CS");
}

#[test]
fn folding_and_fuzzy_limits_count_characters() {
    assert_eq!(
        normalize("Café & Cafe\u{301} Straße"),
        "cafe and cafe strasse"
    );
    let index = catalog(
        json!([
            {"subject":"CS", "number":"1000", "title":"Algorithms and Data"},
            {"subject":"CS", "number":"2000", "title":"東京語 学習理論"}
        ]),
        json!([]),
    );
    for text in ["algoritms", "alxoriyhms", "algorx data", "学習理法"] {
        assert_eq!(find(&index, text).results.len(), 1, "{text}");
    }
    for text in ["algoritms missing", "alxorxyhms", "東西語", "学科理法"] {
        assert!(find(&index, text).results.is_empty(), "{text}");
    }
}

#[test]
fn exact_crn_and_raw_professor_hits_are_independent_of_course_filters() {
    let index = catalog(
        json!([
            {"subject":"CS", "number":"3000", "title":"Design"}
        ]),
        json!([
            {"subject":"CS", "number":"3000", "crn":"01234", "instructors":[{"name":"García, Algos"}]}
        ]),
    );
    let filtered = |text: &str| {
        search(
            &SearchQuery {
                text: text.into(),
                filters: SearchFilters {
                    open_seats_only: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            &index,
        )
    };
    assert_eq!(filtered(" 01234\n").crn_match.unwrap().crn, "01234");
    for text in ["1234", "012345", "01 234", "01234a"] {
        assert!(filtered(text).crn_match.is_none());
    }
    let response = filtered("garc algos");
    assert!(response.results.is_empty());
    assert_eq!(response.instructors[0].display_name, "Algos García");
    assert_eq!(
        find(&index, "garcia").results[0].match_note.as_deref(),
        Some("Taught by Algos García")
    );
    for text in ["g algos", "garc unknown", "01234"] {
        assert!(filtered(text).instructors.is_empty());
    }
}

#[test]
fn professor_limit_uses_display_order_and_topic_hits_require_special_topics() {
    let faculty: Vec<_> = (1..=9)
        .map(|n| json!({"name":format!("Sample{}, Robin{n}", 10-n)}))
        .collect();
    let index = catalog(
        json!([
            {"subject":"CS", "number":"1000", "title":"Design"},
            {"subject":"ZZ", "number":"2000", "title":"Seminar", "specialTopics":true}
        ]),
        json!([
            {"subject":"CS", "number":"1000", "crn":"12345", "title":"Robotics", "instructors":faculty},
            {"subject":"ZZ", "number":"2000", "crn":"12346", "title":"Robotics"}
        ]),
    );
    let hits = find(&index, "sample").instructors;
    assert_eq!(hits.len(), 8);
    assert_eq!(hits[0].display_name, "Robin1 Sample9");
    assert_eq!(hits[7].display_name, "Robin8 Sample2");
    assert_eq!(find(&index, "zz").subjects[0].name, "ZZ");
    let topics = find(&index, "robotics").results;
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].course.subject, "ZZ");
    assert_eq!(topics[0].match_note.as_deref(), Some("Topic match"));
}
