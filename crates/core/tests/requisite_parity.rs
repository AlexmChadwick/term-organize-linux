//! Compact catalog, Banner and plan behavior from Requisite.swift and DegreePlanLogic.swift.

use serde_json::{json, Value};
use std::collections::HashSet;
use termorganize_core::banner::{self, SubjectLookup};
use termorganize_core::course_info::CourseInfo;
use termorganize_core::equivalences::{
    covering_equivalents, declare_equivalence, requisite_satisfied,
};
use termorganize_core::index::CatalogIndex;
use termorganize_core::planlogic::{self, PrereqStatus};
use termorganize_core::*;

fn key(code: &str) -> CourseKey {
    CourseKey::parse(code).unwrap()
}

fn course(code: &str) -> Requisite {
    Requisite::Course(key(code))
}

fn decode(value: Value) -> Requisite {
    serde_json::from_value(value).unwrap()
}

#[test]
fn compact_nodes_skip_nulls_and_only_read_the_selected_variant() {
    let input = json!({
        "and": [
            {"and": null, "or": null, "test": null, "s": "CS", "n": "201M",
             "score": "unused", "minimumGrade": "B", "concurrent": true},
            {"or": [{"test": "Placement", "score": null, "n": false},
                    {"test": "Admission", "score": 12.5}], "test": 42}
        ],
        "or": [{"s": "unused"}], "test": false, "score": [], "n": {}
    });
    let parsed: Requisite = serde_json::from_str(&input.to_string()).unwrap();
    assert_eq!(
        parsed.summary(),
        "CS 201M and (Placement or Admission (12.5))"
    );
    let encoded = serde_json::to_value(&parsed).unwrap();
    assert_eq!(
        encoded,
        json!({"and": [
            {"s": "CS", "n": "201M"},
            {"or": [{"test": "Placement"}, {"test": "Admission", "score": 12.5}]}
        ]})
    );
    assert_eq!(decode(encoded), parsed);
    assert_eq!(
        decode(json!({"and": [], "or": [{}]})),
        Requisite::And(vec![])
    );
}

#[test]
fn malformed_selected_fields_are_errors_even_with_a_valid_fallback() {
    for bad in [
        json!({"and": false, "or": []}),
        json!({"and": null, "or": [null], "test": "Other"}),
        json!({"test": 1, "s": "CS", "n": "1000"}),
        json!({"test": "Placement", "score": "90"}),
        json!({"s": null, "n": "1000"}),
        json!({"s": "CS", "n": 1000}),
        json!({"and": [{"s": "CS"}]}),
        json!([]),
    ] {
        assert!(
            serde_json::from_value::<Requisite>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn raw_conditions_keep_their_boolean_identities_until_simplified() {
    let empty_and = Requisite::And(vec![]);
    let empty_or = Requisite::Or(vec![]);
    assert!(empty_and.is_satisfied(&HashSet::new(), false));
    assert!(!empty_or.is_satisfied(&HashSet::new(), true));
    assert_eq!(empty_and.simplified(), None);
    assert_eq!(empty_or.simplified(), None);
    let a = course("CS 1000");
    let b = course("CS 2000");
    let tree = Requisite::And(vec![
        empty_or,
        Requisite::And(vec![a.clone(), Requisite::Or(vec![b.clone()])]),
        a.clone(),
    ]);
    assert_eq!(tree.referenced_courses(), [key("CS 1000"), key("CS 2000")]);
    assert_eq!(
        tree.simplified(),
        Some(Requisite::And(vec![a.clone(), b, a]))
    );
}

fn table(rows: &[&[&str]]) -> String {
    let mut html = String::from("<table><tbody>");
    for row in rows {
        html.push_str("<tr>");
        for cell in *row {
            html.push_str(&format!("<td>{cell}</td>"));
        }
        html.push_str("</tr>");
    }
    html + "</tbody></table>"
}

#[test]
fn banner_groups_use_parent_connectors_and_do_not_turn_grades_into_scores() {
    let subjects = SubjectLookup::new(&[Subject {
        code: "CS".into(),
        name: "Computer Science".into(),
    }]);
    let html = table(&[
        &["Or", "(", "short row"],
        &[
            "",
            "",
            "",
            "",
            "Computer Science - MMC",
            "201M",
            "UG",
            "B-",
            ")",
        ],
        &[" AND ", "(", "Placement", "87.5", "", "", "", "", ""],
        &["Or", "", "", "", "cs", "2510", "UG", "C", ")"],
        &["and", "(", "Admission", "N/A", "", ""],
    ]);
    let req = banner::prerequisites(&html, &subjects).unwrap();
    assert_eq!(
        req.summary(),
        "CS 201M and (Placement (87.5) or CS 2510) and Admission"
    );
    assert_eq!(req.referenced_courses(), [key("CS 201M"), key("CS 2510")]);
    let taken = HashSet::from([key("CS 201M")]);
    assert!(!req.is_satisfied(&taken, false));
    assert!(req.is_satisfied(&taken, true));
    assert!(!req.is_satisfied(&HashSet::from([key("CS 2510")]), true));
    assert_eq!(
        planlogic::status(Some(&req), &taken, &CourseEquivalences::none()),
        PrereqStatus::Met
    );
}

#[test]
fn banner_corequisites_require_all_courses_from_both_table_shapes() {
    let subjects = SubjectLookup::new(&[]);
    let html = table(&[
        &["CS", "1101", "Lab"],
        &["And", "CS", "1102", "Seminar"],
        &["", "", "Missing"],
        &["CS", "1234"],
    ]);
    let req = banner::corequisites(&html, &subjects).unwrap();
    assert_eq!(
        req,
        Requisite::And(vec![course("CS 1101"), course("CS 1102")])
    );
    assert!(!req.is_satisfied(&HashSet::from([key("CS 1101")]), true));
    assert!(req.is_satisfied(&HashSet::from([key("CS 1101"), key("CS 1102")]), false));
}

fn catalog(courses: Value) -> TermCatalog {
    serde_json::from_value(json!({
        "version": 1,
        "term": {"code": "202710", "bannerDescription": "Fall 2026"},
        "subjects": [{"name": "Computer Science", "code": "CS"}],
        "courses": courses, "sections": [], "campuses": [], "attributes": []
    }))
    .unwrap()
}

#[test]
fn subject_lookup_matches_encoded_and_decomposed_names_before_campus_fallback() {
    let subjects = SubjectLookup::new(&[
        Subject {
            code: "SPAN".into(),
            name: "Estudios de España".into(),
        },
        Subject {
            code: "CAMP".into(),
            name: "Estudios de España - ABC".into(),
        },
    ]);
    let html = table(&[
        &["Estudios de Espa&amp;ntilde;a - MMC", "101M", "Lab"],
        &["ESTUDIOS DE ESPAN\u{303}A - ABC", "102M", "Section"],
        &["Unknown Subject - MMC", "103M", "Lab"],
    ]);
    assert_eq!(
        banner::corequisites(&html, &subjects).unwrap().summary(),
        "SPAN 101M and CAMP 102M and Unknown Subject - MMC 103M"
    );
    assert_eq!(subjects.code("Estudios de España - abc"), "CAMP");
    assert_eq!(
        subjects.code("Estudios de España - mmc"),
        "Estudios de España - mmc"
    );
    assert_eq!(subjects.code("Estudios de Espana"), "Estudios de Espana");
}

#[test]
fn index_repairs_legacy_subjects_before_building_reverse_links_and_course_copies() {
    let input = catalog(json!([
        {"subject":"CS", "number":"201M", "title":"Intro",
         "postreqs":[{"subject":"OLD", "number":"1000"}]},
        {"subject":"CS", "number":"2011", "title":"Lab"},
        {"subject":"CS", "number":"3000", "title":"Advanced",
         "prereqs":{"or":[{"and":[{"s":"Computer Science - MMC","n":"201M"},
                                   {"test":"Admission"}]},
                          {"s":"Unlisted Subject","n":"2000"}]},
         "coreqs":{"s":"Computer Science","n":"2011"}}
    ]));
    let index = CatalogIndex::build(input);
    let target = index.course(&key("CS 3000")).unwrap();
    assert_eq!(
        target.prereqs.as_ref().unwrap().summary(),
        "(CS 201M and Admission) or Unlisted Subject 2000"
    );
    assert_eq!(target.coreqs, Some(course("CS 2011")));
    assert_eq!(&index.courses[2], target);
    assert_eq!(&index.catalog.courses[2], target);
    assert_eq!(
        index.course(&key("CS 201M")).unwrap().postreqs,
        [key("CS 3000")]
    );
    assert!(index.course(&key("CS 2011")).unwrap().postreqs.is_empty());
    assert_eq!(
        planlogic::status(
            target.prereqs.as_ref(),
            &HashSet::from([key("CS 201M")]),
            &CourseEquivalences::none()
        ),
        PrereqStatus::Met
    );

    // A live refresh replaces the old prerequisite. Its former dependent must disappear.
    let mut update = index.catalog.clone();
    update.courses[2].prereqs = Some(course("CS 2011"));
    update.sections.push(
        serde_json::from_value(json!({
            "subject":"CS","number":"3000","crn":"1"
        }))
        .unwrap(),
    );
    let refreshed = index.with_course_refresh(&target.key(), update).unwrap();
    assert!(refreshed
        .course(&key("CS 201M"))
        .unwrap()
        .postreqs
        .is_empty());
    assert_eq!(
        refreshed.course(&key("CS 2011")).unwrap().postreqs,
        [target.key()]
    );
}

#[test]
fn reverse_links_are_sorted_distinct_direct_prerequisites_for_every_copy() {
    let mut input = catalog(json!([
        {"subject":"CS","number":"1000","title":"First"},
        {"subject":"CS","number":"1000","title":"Second"},
        {"subject":"CS","number":"1001","title":"One",
         "prereqs":{"or":[{"s":"CS","n":"1000"},{"s":"CS","n":"1000"}]}},
        {"subject":"CS","number":"201M","title":"Two","prereqs":{"s":"CS","n":"1000"}},
        {"subject":"CS","number":"4000","title":"Three","prereqs":{"s":"CS","n":"1001"},
         "coreqs":{"s":"CS","n":"1000"}}
    ]));
    input.recompute_postreqs();
    input.recompute_postreqs();
    for row in &input.courses[..2] {
        assert_eq!(row.postreqs, [key("CS 201M"), key("CS 1001")]);
    }
    assert_eq!(input.courses[2].postreqs, [key("CS 4000")]);
}

#[test]
fn leads_to_checks_all_paths_and_counts_placement_as_an_alternative() {
    use termorganize_core::index::PrerequisiteRole::{Option, Required, Unknown};
    let input = catalog(json!([
        {"subject":"CS","number":"1000","title":"Intro",
         "postreqs":[{"subject":"CS","number":"9999"},{"subject":"CS","number":"2000"},
                     {"subject":"CS","number":"4000"},{"subject":"CS","number":"3000"},
                     {"subject":"CS","number":"5000"},{"subject":"CS","number":"6000"}]},
        {"subject":"CS","number":"2000","title":"Placement route",
         "prereqs":{"or":[{"s":"CS","n":"1000"},{"test":"Placement","score":90}]}},
        {"subject":"CS","number":"3000","title":"Either route needs Intro",
         "prereqs":{"or":[{"and":[{"s":"CS","n":"1000"},{"s":"CS","n":"1200"}]},
                          {"and":[{"s":"CS","n":"1300"},{"s":"CS","n":"1000"}]}]}},
        {"subject":"CS","number":"4000","title":"Empty path drops out",
         "prereqs":{"or":[{"s":"CS","n":"1000"},{"and":[]}]}},
        {"subject":"CS","number":"5000","title":"Alternative path",
         "prereqs":{"or":[{"and":[{"s":"CS","n":"1000"},{"s":"CS","n":"1200"}]},
                          {"s":"CS","n":"1300"}]}},
        {"subject":"CS","number":"6000","title":"Stale link",
         "prereqs":{"s":"CS","n":"2000"}}
    ]));
    let index = CatalogIndex::build(input);
    let roles = |code| {
        index
            .dependents(&key(code))
            .into_iter()
            .map(|d| (d.key.number, d.role, d.is_offered))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        roles("CS 1000"),
        [
            ("4000".to_string(), Required, true),
            ("3000".to_string(), Required, true),
            ("2000".to_string(), Option, true),
            ("5000".to_string(), Option, true),
            ("6000".to_string(), Unknown, true),
            ("9999".to_string(), Unknown, false),
        ]
    );
    // No catalog row exists for this prerequisite, so scan the term's courses.
    assert_eq!(
        roles("CS 1200"),
        [
            ("3000".to_string(), Option, true),
            ("5000".to_string(), Option, true),
        ]
    );
    assert!(roles("CS 8000").is_empty());
}

#[test]
fn swift_cross_lists_chain_with_banner_exclusions_and_plan_declarations() {
    let mut input = catalog(json!([
        {"subject":"ART","number":"1200","title":"Études et Culture"},
        {"subject":"HIST","number":"1200","title":"E\u{301}TUDES   ET CULTURE"},
        {"subject":"MUS","number":"1200","title":"Etudes et Culture"},
        {"subject":"CS","number":"3000","title":"Project",
         "prereqs":{"and":[{"s":"ART","n":"1200"},{"test":"Placement"}]}}
    ]));
    input.sections = serde_json::from_value(json!([
        {"crn":"1","subject":"ART","number":"1200","crossListCRNs":["2","3","404"]},
        {"crn":"2","subject":"HIST","number":"1200"},
        {"crn":"3","subject":"MUS","number":"1200","crossListCrns":["1"]}
    ]))
    .unwrap();
    let encoded = serde_json::to_value(&input.sections).unwrap();
    assert_eq!(encoded[0]["crossListCRNs"], json!(["2", "3", "404"]));
    assert_eq!(encoded[2]["crossListCRNs"], json!(["1"]));
    assert!(encoded[2].get("crossListCrns").is_none());
    input.recompute_postreqs();
    let index = CatalogIndex::build(input);
    let exclusions =
        banner::mutual_exclusions("Credit excluded for HIST 1200", &SubjectLookup::new(&[]));
    let info =
        CourseInfo::new(key("HIST 1100"), "Old course", "202610", 0.0).with_equivalents(exclusions);
    let catalog_groups = CourseEquivalences::from_catalogs(
        std::slice::from_ref(&index),
        &[(info.key.clone(), info)].into(),
    );
    assert_eq!(
        catalog_groups.groups,
        [vec![key("ART 1200"), key("HIST 1100"), key("HIST 1200")]]
    );
    // Equivalence changes what counts as completed, never the literal reverse links.
    assert!(index.dependents(&key("HIST 1200")).is_empty());
    assert_eq!(index.dependents(&key("ART 1200"))[0].key, key("CS 3000"));

    let mut plan = DegreePlan::default();
    plan.completed
        .push(DegreePlanCourse::catalog(key("ART 1010"), "", 4.0));
    let status = |plan: &DegreePlan| {
        planlogic::prerequisite_status(
            &key("CS 3000"),
            0,
            plan,
            Some(&index),
            None,
            &catalog_groups,
        )
    };
    assert_eq!(status(&plan), PrereqStatus::Missing("ART 1200".into()));
    assert!(declare_equivalence(
        &mut plan,
        key("HIST 1100"),
        key("ART 1010"),
        ""
    ));
    assert_eq!(status(&plan), PrereqStatus::Met);
    assert!(!catalog_groups.are_equivalent(&key("ART 1010"), &key("ART 1200")));

    let tree = index
        .course(&key("CS 3000"))
        .unwrap()
        .prereqs
        .as_ref()
        .unwrap();
    let groups = catalog_groups.merging(&CourseEquivalences::from_declarations(
        &plan.course_equivalences,
    ));
    let mut taken = HashSet::from([key("ART 1010"), key("HIST 1200")]);
    assert!(!requisite_satisfied(tree, &taken, &groups, false));
    assert!(requisite_satisfied(tree, &taken, &groups, true));
    assert_eq!(
        covering_equivalents(tree, &taken, &groups)[&key("ART 1200")],
        key("ART 1010")
    );
    taken.insert(key("ART 1200"));
    assert!(covering_equivalents(tree, &taken, &groups).is_empty());
    assert_eq!(groups.expand(&taken), groups.expand(&groups.expand(&taken)));
}

#[test]
fn only_corequisites_accept_same_term_courses_including_equivalents() {
    let index = CatalogIndex::build(catalog(json!([
        {"subject":"CS","number":"3000","title":"Project",
         "prereqs":{"s":"CS","n":"2000","concurrent":true,"minGrade":"A"},
         "coreqs":{"and":[{"s":"CS","n":"2000"},{"test":"Admission"}]}}
    ])));
    let mut plan = DegreePlan {
        terms: vec![
            DegreePlanTerm::new(PlanSeason::Fall, 2026),
            DegreePlanTerm::new(PlanSeason::Spring, 2027),
            DegreePlanTerm::new(PlanSeason::Fall, 2027),
        ],
        ..DegreePlan::default()
    };
    let target = key("CS 3000");
    plan.terms[1]
        .courses
        .push(DegreePlanCourse::catalog(target.clone(), "", 4.0));
    plan.terms[0]
        .courses
        .push(DegreePlanCourse::other("CS 2000", "", 4.0));
    declare_equivalence(&mut plan, key("CS 2500"), key("CS 2000"), "");
    let eq = CourseEquivalences::none();
    let check = |plan: &DegreePlan| {
        let unexpected =
            |_: &CourseKey| -> Option<Option<Requisite>> { panic!("loaded details must win") };
        (
            planlogic::prerequisite_status(&target, 1, plan, Some(&index), Some(&unexpected), &eq),
            planlogic::corequisite_status(&target, 1, plan, Some(&index), Some(&unexpected), &eq),
        )
    };
    let missing = PrereqStatus::Missing("CS 2000".into());
    let met = PrereqStatus::Met;
    plan.terms[2]
        .courses
        .push(DegreePlanCourse::catalog(key("CS 2500"), "", 4.0));
    assert_eq!(check(&plan), (missing.clone(), missing.clone()));
    let row = plan.terms[2].courses.pop().unwrap();
    plan.terms[1].courses.push(row);
    assert_eq!(check(&plan), (missing, met.clone()));
    let row = plan.terms[1].courses.pop().unwrap();
    plan.terms[0].courses.push(row);
    assert_eq!(check(&plan), (met.clone(), met.clone()));
    let row = plan.terms[0].courses.pop().unwrap();
    plan.completed.push(row);
    assert_eq!(check(&plan), (met.clone(), met));
    assert_eq!(
        termorganize_core::degree_audit::unchecked_reason("Minimum grade of B-"),
        Some("Not checked: plans don’t include grades")
    );
}

#[test]
fn corequisite_lookup_distinguishes_a_stub_from_a_known_empty_table() {
    let index = CatalogIndex::build(catalog(json!([
        {"subject":"CS","number":"1000","title":"Stub","detailsLoaded":false},
        {"subject":"CS","number":"2000","title":"Loaded","prereqs":{"s":"CS","n":"1000"}}
    ])));
    let plan = DegreePlan::default();
    let check = |code, result: Option<Option<Requisite>>| {
        planlogic::corequisite_status(
            &key(code),
            0,
            &plan,
            Some(&index),
            Some(&|_| result.clone()),
            &CourseEquivalences::none(),
        )
    };
    assert_eq!(check("CS 1000", None), PrereqStatus::Unknown);
    assert_eq!(check("CS 1000", Some(None)), PrereqStatus::Met);
    assert_eq!(check("CS 9999", None), PrereqStatus::Unknown);
    assert_eq!(
        check("CS 1000", Some(Some(course("CS 1001")))),
        PrereqStatus::Missing("CS 1001".into())
    );
    assert_eq!(
        check("CS 2000", Some(Some(course("CS 1001")))),
        PrereqStatus::Met
    );
}

#[test]
fn nested_choices_match_the_truth_table_and_cheapest_unmet_path() {
    let req = decode(json!({"or":[
        {"and":[{"s":"CS","n":"1000"},{"s":"CS","n":"1100"}]},
        {"and":[{"s":"CS","n":"1200"},{"or":[{"s":"CS","n":"1300"},{"test":"Placement"}]}]}
    ]}));
    let keys = req.referenced_courses();
    let eq = CourseEquivalences::none();
    for mask in 0u8..16 {
        let taken = keys
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, k)| k.clone())
            .collect();
        for assume_tests in [false, true] {
            let expected = mask & 3 == 3 || (mask & 4 != 0 && (assume_tests || mask & 8 != 0));
            assert_eq!(req.is_satisfied(&taken, assume_tests), expected);
        }
        let met = mask & 3 == 3 || mask & 4 != 0;
        assert_eq!(planlogic::missing_count(&req, &taken, &eq), i32::from(!met));
        let expected = if met {
            None
        } else {
            // The first path wins ties.
            let needed = match mask & 3 {
                1 => "CS 1100",
                2 => "CS 1000",
                _ => "CS 1200",
            };
            Some(format!("{needed} or another option"))
        };
        assert_eq!(planlogic::unmet_summary(&req, &taken, &eq), expected);
    }
}
