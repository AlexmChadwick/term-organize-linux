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
