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
            {"subject":"ECON", "number":"1100", "title":"Political Economy"},
            {"subject":"CS", "number":"1200", "title":"Design"},
            {"subject":"CS", "number":"2100", "title":"Program Design and Implementation 1"}
        ]),
        json!([]),
    );
    assert_eq!(find(&index, "poli").results[0].course.code(), "ECON 1100");
    for text in ["cs1", "CS 12"] {
        let results = find(&index, text).results;
        assert_eq!(results.len(), 1, "{text}");
        assert_eq!(results[0].course.number, "1200");
    }
    assert!(find(&index, "polisci").results.is_empty());
    assert_eq!(find(&index, "compsci").subjects[0].code, "CS");
}

#[test]
fn stop_words_still_supply_intro_and_title_bonuses() {
    let index = catalog(
        json!([{"subject":"CS", "number":"1000", "title":"The Art", "description":"and"}]),
        json!([]),
    );
    // With only stop words, all must match, but a single title hit earns the bonus.
    let hits = find(&index, "the and");
    assert_eq!(hits.results[0].score, 40.0 + 6.0 + 25.0 - 0.1);
    assert_eq!(hits.results[0].match_note, None);
    assert!(find(&index, "the of").results.is_empty());
    let hits = find(&index, "intro to art");
    assert_eq!(hits.results[0].score, 40.0 + 25.0 + 15.0 - 0.1);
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
fn search_counts_whole_graphemes_for_prefixes_and_fuzzy_matches() {
    let index = catalog(
        json!([
            {"subject":"CS", "number":"1000", "title":"हिंदी"},
            {"subject":"CS", "number":"2000", "title":"हिंदीभाषा"},
            {"subject":"CS", "number":"3000", "title":"हिंदीभाषाविज्ञान"}
        ]),
        json!([]),
    );
    for text in ["हिंदा", "हिंदी"] {
        assert_eq!(normalize(text), text);
        assert_eq!(grapheme_count(text), 2);
    }
    let compound = normalize("हिंदीभाषाविज्ञान");
    assert_eq!(compound, "हिंदीभाषाविज्ञान");
    assert_eq!(grapheme_count(&compound), 7);

    // Too short for fuzzy matching, or a prefix that ends inside दी.
    for text in ["हिंदा", "हिंद", "हिं"] {
        assert!(find(&index, text).results.is_empty(), "{text}");
    }
    assert_eq!(find(&index, "हिंदी").results.len(), 3);

    // Replacing the whole last grapheme costs one edit, even in a longer word's prefix.
    let query = "हिंदीभाषी";
    assert_eq!(grapheme_count(query), 4);
    assert_eq!(edit_distance("हिंदी", "हिंका", 1), 1);
    assert_eq!(edit_distance("हिंदीभाषा", "हिंदीभूति", 2), 2);
    let hits = find(&index, query).results;
    let numbers: Vec<_> = hits.iter().map(|hit| hit.course.number.as_str()).collect();
    assert_eq!(numbers, ["2000", "3000"]);
    assert!(find(&index, "हिंदीभूति").results.is_empty());
}

#[test]
fn subject_instructor_and_description_limits_use_graphemes() {
    let index = catalog(
        json!([
            {"subject":"CS", "number":"1000", "title":"Seminar"},
            {"subject":"CS", "number":"2000", "title":"Reading", "description":"हिंदी"}
        ]),
        json!([
            {"subject":"CS", "number":"1000", "crn":"12345", "instructors":[{"name":"Sample, हिंदी"}]}
        ]),
    );
    assert!(find(&index, "हिं").instructors.is_empty());
    assert!(find(&index, "हिंद").instructors.is_empty());
    let hits = find(&index, "हिंदी");
    assert_eq!(hits.instructors.len(), 1);
    assert_eq!(hits.results.len(), 1);
    assert_eq!(hits.results[0].course.number, "1000");
    assert_eq!(
        hits.results[0].match_note.as_deref(),
        Some("Taught by हिंदी Sample")
    );

    let mut term = index.catalog;
    term.subjects[0].name = "हिंदीभाषाविज्ञान".into();
    let index = CatalogIndex::build(term);
    assert!(find(&index, "हिंदी").subjects.is_empty());
    assert_eq!(find(&index, "हिंदीभाषा").subjects[0].code, "CS");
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
fn localized_search_order() {
    // Run with a fresh process-wide collator, without mutating other tests' locale.
    let Ok(locale) = std::env::var("TEST_COLLATION_LOCALE") else {
        for locale in ["en_US.UTF-8", "sv_SE.UTF-8"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "search::tests::localized_search_order"])
                .env("TEST_COLLATION_LOCALE", locale)
                .env("LC_ALL", locale)
                .status()
                .unwrap();
            assert!(status.success(), "{locale}");
        }
        return;
    };
    let faculty = [
        "Sample, Zoe",
        "Sample, Éva",
        "Sample, Drew",
        "Sample, Blair",
        "Sample, Ada10",
        "Sample, Casey",
        "Sample, Ada2",
        "Sample, Dana",
        "Sample, Alex",
    ]
    .map(|name| json!({"name":name}));
    let index = catalog(
        json!([
            {"subject":"CS", "number":"1000", "title":"Zoology"},
            {"subject":"CS", "number":"2000", "title":"Études 10"},
            {"subject":"CS", "number":"3000", "title":"Études 2"},
            {"subject":"CS", "number":"4000", "title":"Ångström"}
        ]),
        json!([
            {"subject":"CS", "number":"1000", "crn":"12345", "instructors":faculty}
        ]),
    );
    let hits = find(&index, "sample").instructors;
    assert_eq!(
        hits.iter().map(|hit| hit.name.as_str()).collect::<Vec<_>>(),
        [
            "Sample, Ada2",
            "Sample, Ada10",
            "Sample, Alex",
            "Sample, Blair",
            "Sample, Casey",
            "Sample, Dana",
            "Sample, Drew",
            "Sample, Éva",
        ]
    );
    let query = SearchQuery {
        sort: SearchSort::Title,
        ..Default::default()
    };
    let titles: Vec<_> = search(&query, &index)
        .results
        .into_iter()
        .map(|hit| hit.course.title)
        .collect();
    if locale == "sv_SE.UTF-8" {
        assert_eq!(titles, ["Études 2", "Études 10", "Zoology", "Ångström"]);
    } else {
        assert_eq!(titles, ["Ångström", "Études 2", "Études 10", "Zoology"]);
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

#[test]
fn instructor_order_and_topic_words_survive_section_filtering() {
    let index = catalog(
        json!([
            {"subject":"CS", "number":"3000", "title":"Topics", "specialTopics":true},
            {"subject":"CS", "number":"1000", "title":"Lecture"}
        ]),
        json!([
            {"subject":"CS", "number":"3000", "crn":"10001", "title":"Art & Science",
             "seatsRemaining":3, "instructors":[{"name":"Sample, C"},
                {"name":"Sample, B", "primary":true}, {"name":"Sample, A", "primary":true}]},
            {"subject":"CS", "number":"1000", "crn":"10002", "instructors":[{"name":"Sample, B"}]},
            {"subject":"CS", "number":"3000", "crn":"10003", "title":"Closed Seminar",
             "instructors":[{"name":"Sample, D"}]},
            {"subject":"CS", "number":"3000", "crn":"10004", "title":"Art",
             "seatsRemaining":2, "instructors":[{"name":"Sample, B"}, {"name":"Sample, E"}]}
        ]),
    );
    let instructor = index
        .instructors
        .iter()
        .find(|i| i.display_name == "B Sample")
        .unwrap();
    assert_eq!(instructor.crns, ["10001", "10002", "10004"]);
    assert_eq!(
        instructor.course_keys,
        [index.courses[1].key(), index.courses[0].key()]
    );
    let doc = &index.documents[0];
    assert_eq!(
        doc.topic_words,
        ["art", "and", "science", "closed", "seminar", "art"]
    );
    assert_eq!(
        doc.instructor_names,
        ["B Sample", "A Sample", "C Sample", "D Sample", "E Sample"]
    );
    // The document includes closed sections, but the stats only describe open ones.
    let hits = search(
        &SearchQuery {
            text: "seminar".into(),
            filters: HomeQuickSearch::OpenSeats.filters(),
            ..Default::default()
        },
        &index,
    );
    assert_eq!(hits.results.len(), 1);
    let hit = &hits.results[0];
    assert_eq!(hit.match_note.as_deref(), Some("Topic match"));
    assert_eq!(
        hit.stats.instructor_names,
        ["B Sample", "A Sample", "C Sample", "E Sample"]
    );
    assert_eq!(hit.stats.seats_remaining, 5);
}

#[test]
fn number_order_uses_the_digit_prefix_then_the_original_number() {
    let numbers = ["10", "2B", "A", "2A", "002", "99999999999", "2"];
    let index = catalog(
        json!(numbers.map(|number| json!({
            "subject":"CS", "number":number, "title":"The"
        }))),
        json!([]),
    );
    for text in ["", "the"] {
        let hits = find(&index, text);
        let ordered: Vec<_> = hits
            .results
            .iter()
            .map(|hit| hit.course.number.as_str())
            .collect();
        assert_eq!(ordered, ["99999999999", "A", "002", "2", "2A", "2B", "10"]);
    }
}

#[test]
fn combined_filters_require_one_qualifying_section_and_sort_by_its_seats() {
    let course = |number: &str| {
        json!({
            "subject":"CS", "number":number, "title":"Algorithms",
            "attributes":["NCND","NCFQ"], "minCredits":1, "maxCredits":4
        })
    };
    let section = |number: &str, crn: &str, seats: i32| {
        json!({
            "subject":"CS", "number":number, "crn":crn, "seatsRemaining":seats,
            "campus":"Boston", "instructionMethod":"Online", "classType":"Lecture",
            "honors":true, "meetings":[
                {"days":2,"start":540,"end":600},
                {"days":32,"start":480,"end":700,"kind":"Final Exam"},
                {"days":32}
            ]
        })
    };
    let mut other_campus = section("5000", "10001", 40);
    other_campus["campus"] = json!("Seattle");
    let mut queued = section("5002", "10004", 10);
    queued["waitlistCount"] = json!(1);
    let mut extra_meeting = section("5002", "10005", 12);
    extra_meeting["meetings"][1]["kind"] = json!("Lecture");
    let mut missing_path = course("5003");
    missing_path["attributes"] = json!(["NCND"]);
    let index = catalog(
        json!([course("5000"), course("5001"), course("5002"), missing_path]),
        json!([
            other_campus,
            section("5000", "10002", 2),
            section("5001", "10003", 5),
            queued,
            extra_meeting,
            section("5003", "10006", 9)
        ]),
    );
    let mut query = SearchQuery {
        filters: SearchFilters {
            subjects: HashSet::from(["CS".into()]),
            nupaths: HashSet::from([NuPath::Nd, NuPath::Fq]),
            levels: HashSet::from([5]),
            course_level: CourseLevel::Grad,
            min_credits: Some(4.0),
            max_credits: Some(4.0),
            no_prerequisites: true,
            no_corequisites: true,
            campuses: HashSet::from(["Boston".into()]),
            class_types: HashSet::from(["Lecture".into()]),
            honors_only: true,
            open_seats_only: true,
            instruction: InstructionFilter::Online,
            allowed_days: Some(DaySet::MONDAY),
            starts_after: Some(540),
            ends_before: Some(600),
        },
        sort: SearchSort::OpenSeats,
        ..Default::default()
    };
    assert_eq!(query.filters.active_count(), 14);
    for text in ["", "cs5", "algo"] {
        query.text = text.into();
        let results = search(&query, &index).results;
        let rows: Vec<_> = results
            .iter()
            .map(|r| {
                (
                    r.course.number.as_str(),
                    r.stats.section_count,
                    r.stats.seats_remaining,
                )
            })
            .collect();
        assert_eq!(rows, [("5001", 1, 5), ("5000", 1, 2)], "{text}");
    }
    query.filters.starts_after = Some(541);
    assert!(search(&query, &index).results.is_empty());
    query.filters.starts_after = None;
    query.filters.ends_before = Some(599);
    assert!(search(&query, &index).results.is_empty());
    query.filters.ends_before = None;
    query.filters.course_level = CourseLevel::Undergrad;
    assert!(search(&query, &index).results.is_empty());
}
