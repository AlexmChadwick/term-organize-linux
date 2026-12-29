//! A chosen CRN stays the section. Special topics share a course number, so a
//! section is the term plus the CRN. A degree plan may list the same subject
//! and number more than once; a schedule still needs a distinct CRN for each copy.

use std::collections::HashSet;
use termorganize_core::catalog::{self, BannerAttribute, BannerSection};
use termorganize_core::degree_audit::{AuditStatus, DegreeAudit, DegreeCourseAttributes};
use termorganize_core::index::CatalogIndex;
use termorganize_core::model::*;
use termorganize_core::planlogic::{self, repeated_course_allowed};
use termorganize_core::program_parser;
use termorganize_core::reorder::{self, Move, Suggestion};
use termorganize_core::schedule::{self, Limits, ScheduleSort};
use termorganize_core::CourseEquivalences;
use uuid::Uuid;

fn index(courses: serde_json::Value, sections: serde_json::Value) -> CatalogIndex {
    let value = serde_json::json!({
        "version": 1,
        "term": { "code": "202710", "bannerDescription": "Fall 2026 Semester" },
        "courses": courses,
        "sections": sections,
        "subjects": [],
        "attributes": [],
        "campuses": []
    });
    CatalogIndex::build(serde_json::from_value(value).unwrap())
}

fn course(
    subject: &str,
    number: &str,
    title: &str,
    credits: f64,
    topics: bool,
) -> serde_json::Value {
    serde_json::json!({
        "subject": subject,
        "number": number,
        "title": title,
        "minCredits": credits,
        "maxCredits": credits,
        "specialTopics": topics
    })
}

fn section(crn: &str, subject: &str, number: &str, start: i32, end: i32) -> serde_json::Value {
    serde_json::json!({
        "crn": crn,
        "subject": subject,
        "number": number,
        "sectionNumber": "01",
        "meetings": [{ "days": 2, "start": start, "end": end }]
    })
}

fn plan_with(keys: &[&str], selected: &[&str]) -> SchedulePlan {
    let mut plan = SchedulePlan {
        id: Uuid::new_v4(),
        name: "Plan".into(),
        term_code: "202710".into(),
        courses: vec![],
        selected_crns: selected.iter().map(|crn| (*crn).to_string()).collect(),
        filters: ScheduleFilters::default(),
        preferences: None,
        favorite_combinations: vec![],
        is_primary: false,
        created_at: 0.0,
        updated_at: 0.0,
    };
    for (offset, code) in keys.iter().enumerate() {
        plan.courses.push(PlanCourse {
            id: uuid::Uuid::new_v4(),
            key: CourseKey::parse(code).unwrap(),
            is_required: true,
            excluded_crns: HashSet::new(),
            color_index: offset as i32,
            pinned_crn: None,
            degree_row_id: None,
            degree_row_choices: vec![],
            credits: None,
        });
    }
    plan
}

fn crns_of(result: &schedule::GenerationResult) -> Vec<Vec<String>> {
    result
        .schedules
        .iter()
        .map(|schedule| schedule.crns.clone())
        .collect()
}

#[test]
fn generation_keeps_a_pinned_crn() {
    let catalog = index(
        serde_json::json!([
            course("CS", "2500", "Fundamentals 1", 4.0, false),
            course("CS", "2510", "Fundamentals 2", 4.0, false)
        ]),
        serde_json::json!([
            section("11111", "CS", "2500", 540, 600),
            section("22222", "CS", "2500", 660, 720),
            section("33333", "CS", "2510", 780, 840)
        ]),
    );
    let plan = plan_with(&["CS 2500", "CS 2510"], &["11111", "33333"]);
    let inputs = schedule::inputs_for(&plan, &catalog);
    assert_eq!(
        inputs[0]
            .sections
            .iter()
            .map(|section| section.crn.as_str())
            .collect::<Vec<_>>(),
        vec!["11111"]
    );
    let result = schedule::generate(
        &inputs,
        &ScheduleFilters::default(),
        &SchedulePreferences::default(),
        ScheduleSort::Best,
        &Limits::default(),
    );
    assert!(!result.schedules.is_empty());
    for schedule in crns_of(&result) {
        assert!(schedule.iter().any(|crn| crn == "11111"));
        assert!(schedule.iter().all(|crn| crn != "22222"));
    }
}

#[test]
fn special_topics_that_share_a_number_are_not_merged() {
    let catalog = index(
        serde_json::json!([course("CS", "5976", "Special Topics", 4.0, true)]),
        serde_json::json!([
            section("44444", "CS", "5976", 540, 600),
            section("55555", "CS", "5976", 660, 720)
        ]),
    );
    let plan = plan_with(&["CS 5976"], &["44444", "55555"]);
    let resolved = schedule::ResolvedPlan::resolve(&plan, Some(&catalog));
    assert_eq!(resolved.entries.len(), 1);
    assert_eq!(resolved.entries[0].selected.len(), 2);
    assert!((resolved.credits_min - 8.0).abs() < 1e-9);
    let inputs = schedule::inputs_for(&plan, &catalog);
    assert_eq!(inputs.len(), 2, "each pinned topic is its own course");
    let result = schedule::generate(
        &inputs,
        &ScheduleFilters::default(),
        &SchedulePreferences::default(),
        ScheduleSort::Best,
        &Limits::default(),
    );
    assert!(!result.schedules.is_empty());
    for schedule in crns_of(&result) {
        let set: HashSet<&str> = schedule.iter().map(String::as_str).collect();
        assert_eq!(set, HashSet::from(["44444", "55555"]));
    }
}

#[test]
fn two_rows_claim_distinct_crns() {
    let catalog = index(
        serde_json::json!([course("CS", "5976", "Special Topics", 4.0, true)]),
        serde_json::json!([
            section("44444", "CS", "5976", 540, 600),
            section("55555", "CS", "5976", 660, 720)
        ]),
    );
    let mut plan = plan_with(&["CS 5976", "CS 5976"], &["44444", "55555"]);
    plan.courses[0].pinned_crn = Some("44444".into());
    plan.courses[1].pinned_crn = Some("55555".into());
    let resolved = schedule::ResolvedPlan::resolve(&plan, Some(&catalog));
    assert_eq!(resolved.entries[0].selected[0].crn, "44444");
    assert_eq!(resolved.entries[1].selected[0].crn, "55555");
    assert!((resolved.credits_min - 8.0).abs() < 1e-9);
}

#[test]
fn removing_the_second_legacy_row_leaves_the_first_row_intact() {
    let catalog = index(
        serde_json::json!([course("CS", "5976", "Special Topics", 4.0, true)]),
        serde_json::json!([
            section("44444", "CS", "5976", 540, 600),
            section("55555", "CS", "5976", 660, 720)
        ]),
    );
    let mut data = UserData::default();
    let plan = schedule::create_plan(&mut data, "Plan", "202710");
    schedule::add_course(
        &mut data,
        plan.id,
        CourseKey::parse("CS 5976").unwrap(),
        true,
    );
    schedule::update_plan(&mut data, plan.id, |plan| {
        plan.courses[0].is_required = false;
        plan.courses[0].color_index = 7;
        plan.courses.push(PlanCourse {
            id: uuid::Uuid::new_v4(),
            key: CourseKey::parse("CS 5976").unwrap(),
            is_required: true,
            excluded_crns: HashSet::new(),
            color_index: 1,
            pinned_crn: Some("55555".into()),
            degree_row_id: None,
            degree_row_choices: vec![],
            credits: None,
        });
        plan.selected_crns = vec!["44444".into(), "55555".into()];
    });
    let saved = schedule::plan_by_id(&data, plan.id).unwrap();
    let mut legacy = serde_json::to_value(saved).unwrap();
    for row in legacy["courses"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("id");
    }
    let loaded: SchedulePlan = serde_json::from_value(legacy).unwrap();
    let first = loaded.courses[0].clone();
    let second_id = loaded.courses[1].id;
    assert_ne!(first.id, second_id);
    let serialized = serde_json::to_string(&loaded).unwrap();
    let loaded: SchedulePlan = serde_json::from_str(&serialized).unwrap();
    schedule::update_plan(&mut data, plan.id, |plan| *plan = loaded);
    let removal = schedule::remove_plan_row(&mut data, plan.id, second_id, Some(&catalog))
        .expect("second row remains addressable after reload");
    assert_eq!(removal.course.id, second_id);
    let after = schedule::plan_by_id(&data, plan.id).unwrap();
    assert_eq!(after.courses.len(), 1);
    assert_eq!(after.courses[0], first);
    assert_eq!(after.selected_crns, ["44444"]);
    assert_eq!(
        schedule::pinned_sections(after, Some(&catalog))[0][0].crn,
        "44444"
    );
}

fn plan_json_with_row_ids(ids: &[Option<&str>]) -> serde_json::Value {
    let rows: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let mut row = serde_json::json!({
                "key": {"subject": "CS", "number": "5976"},
                "colorIndex": i,
                "pinnedCrn": format!("{}", 44444 + i)
            });
            if let Some(id) = id {
                row["id"] = serde_json::json!(id);
            }
            row
        })
        .collect();
    serde_json::json!({
        "id": "11111111-2222-4333-8444-555555555555",
        "name": "Plan",
        "termCode": "202710",
        "courses": rows,
        "selectedCRNs": ["44444", "44445"]
    })
}

#[test]
fn removing_the_second_duplicate_id_copy_removes_only_it() {
    let same = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let loaded: SchedulePlan =
        serde_json::from_value(plan_json_with_row_ids(&[Some(same), Some(same)])).unwrap();
    assert_eq!(loaded.courses[0].id.to_string(), same);
    assert_ne!(loaded.courses[0].id, loaded.courses[1].id);
    let first = loaded.courses[0].clone();
    let second_id = loaded.courses[1].id;
    let mut data = UserData::default();
    data.plans.push(loaded);
    let plan_id = data.plans[0].id;
    let removal = schedule::remove_plan_row(&mut data, plan_id, second_id, None)
        .expect("second copy is addressable");
    assert_eq!(removal.course.pinned_crn.as_deref(), Some("44445"));
    let after = schedule::plan_by_id(&data, plan_id).unwrap();
    assert_eq!(after.courses, [first]);
}

#[test]
fn empty_and_repeated_row_ids_are_reassigned() {
    let nil = "00000000-0000-0000-0000-000000000000";
    let ids = [
        Some(nil),
        Some(nil),
        None,
        Some("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"),
    ];
    let loaded: SchedulePlan = serde_json::from_value(plan_json_with_row_ids(&ids)).unwrap();
    let unique: HashSet<_> = loaded.courses.iter().map(|row| row.id).collect();
    assert_eq!(unique.len(), 4);
    assert!(loaded.courses.iter().all(|row| !row.id.is_nil()));
    assert_eq!(
        loaded.courses[3].id.to_string(),
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
    );
}

#[test]
fn reassigned_row_ids_never_take_a_later_rows_unique_id() {
    let repeated = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let later = "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let json = plan_json_with_row_ids(&[Some(repeated), Some(repeated), Some(later)]);
    let loaded: SchedulePlan = serde_json::from_value(json).unwrap();
    assert_eq!(loaded.courses[0].id.to_string(), repeated);
    assert_eq!(loaded.courses[2].id.to_string(), later);
    let unique: HashSet<_> = loaded.courses.iter().map(|row| row.id).collect();
    assert_eq!(unique.len(), 3);

    // Learn the id row 1 would be given, then keep it on row 2 instead.
    let mut probe = loaded.clone();
    probe.courses[1].id = Uuid::nil();
    probe.normalize_row_ids();
    let derived = probe.courses[1].id;
    let mut plan = loaded;
    plan.courses[1].id = plan.courses[0].id;
    plan.courses[2].id = derived;
    plan.normalize_row_ids();
    assert_eq!(plan.courses[0].id.to_string(), repeated);
    assert_eq!(plan.courses[2].id, derived);
    assert_ne!(plan.courses[1].id, derived);
    assert_ne!(plan.courses[1].id, plan.courses[0].id);
}

#[test]
fn legacy_row_ids_are_the_same_on_every_load() {
    let json = plan_json_with_row_ids(&[None, None]);
    let a: SchedulePlan = serde_json::from_value(json.clone()).unwrap();
    let b: SchedulePlan = serde_json::from_value(json).unwrap();
    let ids = |plan: &SchedulePlan| plan.courses.iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids(&a), ids(&b));
    assert_ne!(a.courses[0].id, a.courses[1].id);
}

#[test]
fn duplicate_course_numbers_require_distinct_crns() {
    let key = CourseKey::parse("CS 5976").unwrap();
    assert!(repeated_course_allowed(Vec::<Option<&str>>::new(), None));
    assert!(!repeated_course_allowed([None], None));
    assert!(!repeated_course_allowed([Some("44444")], None));
    assert!(!repeated_course_allowed([Some("44444")], Some("44444")));
    assert!(repeated_course_allowed([Some("44444")], Some("55555")));
    assert!(!repeated_course_allowed(
        [None, Some("44444")],
        Some("55555")
    ));

    let mut allowed = DegreePlan::default();
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    let mut first = DegreePlanCourse::catalog(key.clone(), "Directed Study", 4.0);
    first.crn = Some("44444".into());
    let mut second = DegreePlanCourse::catalog(key.clone(), "Directed Study", 4.0);
    second.crn = Some("55555".into());
    term.courses = vec![first, second];
    allowed.terms = vec![term];
    assert!(planlogic::duplicate_keys(&allowed).is_empty());
    assert!((allowed.planned_credits() - 8.0).abs() < 1e-9);

    let mut blocked = allowed.clone();
    blocked.terms[0].courses[1].crn = Some("44444".into());
    assert_eq!(
        planlogic::duplicate_keys(&blocked),
        HashSet::from([key.clone()])
    );

    let mut unpinned = allowed.clone();
    unpinned.terms[0].courses[0].crn = None;
    unpinned.terms[0].courses[1].crn = None;
    assert_eq!(
        planlogic::duplicate_keys(&unpinned),
        HashSet::from([key.clone()])
    );
}

#[test]
fn audit_nupath_and_credits_count_each_pinned_copy() {
    let page = r#"<div id="programrequirementstextcontainer" class="tab_content">
        <h2>Major Requirements</h2>
        <table class="sc_courselist"><tbody>
        <tr class="even"><td colspan="2"><span class="courselistcomment">Complete 8 semester hours of the following:</span></td><td class="hourscol">8</td></tr>
        <tr class="odd lastrow"><td class="codecol"><a class="bubblelink code">CS&#160;5976</a></td><td>Directed Study</td><td class="hourscol">4</td></tr>
        </tbody></table>
        <p>Complete the NUpath requirements.</p>
        </div>"#;
    let requirements = program_parser::requirements_from_html(
        page,
        CatalogYear::new(2025),
        CatalogProgram {
            title: "Test".into(),
            path: "test".into(),
        },
    )
    .expect("requirements");
    let key = CourseKey::parse("CS 5976").unwrap();
    let mut plan = DegreePlan {
        name: "Topics".into(),
        ..DegreePlan::default()
    };
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    let mut first = DegreePlanCourse::catalog(key.clone(), "Directed Study", 4.0);
    first.crn = Some("44444".into());
    let mut second = DegreePlanCourse::catalog(key.clone(), "Directed Study", 4.0);
    second.crn = Some("55555".into());
    term.courses = vec![first.clone(), second];
    plan.terms = vec![term];
    let mut attributes = DegreeCourseAttributes::none();
    attributes
        .nupaths
        .insert(key.clone(), HashSet::from([NuPath::Wi]));
    let audit = DegreeAudit::run(
        &plan,
        &requirements,
        &CourseEquivalences::none(),
        &attributes,
    );
    assert!((audit.planned_hours - 8.0).abs() < 1e-9);
    let nupath = audit
        .note_checks
        .iter()
        .find(|check| {
            matches!(
                check.kind,
                termorganize_core::degree_audit::NoteKind::Nupath
            )
        })
        .expect("nupath");
    let writing = nupath
        .items
        .iter()
        .find(|item| item.title.contains("Writing Intensive"))
        .expect("writing intensive");
    assert_eq!(writing.status, Some(AuditStatus::Planned));
    assert_eq!(writing.courses.len(), 2);

    let mut once = plan.clone();
    once.terms[0].courses[1].crn = None;
    once.terms[0].courses[0].crn = None;
    let merged = DegreeAudit::run(
        &once,
        &requirements,
        &CourseEquivalences::none(),
        &attributes,
    );
    assert!(
        (merged.planned_hours - 8.0).abs() < 1e-9,
        "each copy still counts, including a repeat with no CRN"
    );
    let mut ids: Vec<String> = merged
        .rule_results()
        .into_iter()
        .flat_map(|result| result.used.iter())
        .chain(merged.unused.iter())
        .map(|use_| use_.id())
        .filter(|id| id.starts_with("CS 5976"))
        .collect();
    ids.sort();
    assert_eq!(ids, ["CS 5976", "CS 5976 (2)"]);
    let _ = first;
}

#[test]
fn reordering_a_pinned_course_keeps_its_crn() {
    let key = CourseKey::parse("CS 5976").unwrap();
    let mut first = DegreePlanCourse::catalog(key.clone(), "Networks", 4.0);
    first.crn = Some("44444".into());
    let mut second = DegreePlanCourse::catalog(key.clone(), "Graphics", 4.0);
    second.crn = Some("55555".into());
    let fall = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    let spring = DegreePlanTerm::new(PlanSeason::Spring, 2027);
    let mut plan = DegreePlan {
        terms: vec![
            DegreePlanTerm {
                courses: vec![first, second],
                ..fall
            },
            spring.clone(),
        ],
        ..DegreePlan::default()
    };
    let from = plan.terms[0].id;
    let to = plan.terms[1].id;
    reorder::apply(
        &Suggestion {
            id: "move".into(),
            moves: vec![Move {
                course: key.clone(),
                from,
                to,
            }],
            title: "Move CS 5976".into(),
            reasons: vec![],
            adds_semester: None,
        },
        &mut plan,
    );
    assert_eq!(plan.terms[0].courses.len(), 1);
    assert_eq!(plan.terms[1].courses.len(), 1);
    let crns: HashSet<_> = plan
        .terms
        .iter()
        .flat_map(|term| term.courses.iter())
        .map(|course| course.crn.clone().unwrap())
        .collect();
    assert_eq!(crns, HashSet::from(["44444".into(), "55555".into()]));

    let mut same = DegreePlanCourse::catalog(key.clone(), "Directed Study", 4.0);
    same.crn = None;
    plan.terms[1].courses.push(same);
    reorder::apply(
        &Suggestion {
            id: "again".into(),
            moves: vec![Move {
                course: key,
                from: plan.terms[0].id,
                to: plan.terms[1].id,
            }],
            title: "Move CS 5976".into(),
            reasons: vec![],
            adds_semester: None,
        },
        &mut plan,
    );
    assert!(plan.terms[0].courses.is_empty());
    assert_eq!(plan.terms[1].courses.len(), 3);
    let crns: Vec<_> = plan.terms[1]
        .courses
        .iter()
        .map(|course| course.crn.clone())
        .collect();
    assert_eq!(crns, vec![Some("44444".into()), None, Some("55555".into())]);
    let _ = spring;
}

#[test]
fn refreshing_a_topics_number_does_not_drop_the_other_crn() {
    let mut catalog = index(
        serde_json::json!([course("CS", "5976", "Special Topics", 4.0, true)]),
        serde_json::json!([
            section("44444", "CS", "5976", 540, 600),
            section("55555", "CS", "5976", 660, 720)
        ]),
    )
    .catalog;
    let key = CourseKey::parse("CS 5976").unwrap();
    catalog::apply_course_refresh(
        &mut catalog,
        &key,
        &[BannerSection {
            course_reference_number: "44444".into(),
            course_number: "5976".into(),
            subject: "CS".into(),
            course_title: Some("Special Topics".into()),
            section_attributes: Some(vec![BannerAttribute {
                code: "TOPC".into(),
                description: Some("Special Topics".into()),
            }]),
            ..BannerSection::default()
        }],
        1.0,
    );
    let crns: HashSet<_> = catalog
        .sections
        .iter()
        .map(|section| section.crn.as_str())
        .collect();
    assert_eq!(crns, HashSet::from(["44444", "55555"]));
}

#[test]
fn refreshing_a_normal_course_still_replaces_its_sections() {
    let mut catalog = index(
        serde_json::json!([course("CS", "2500", "Fundamentals 1", 4.0, false)]),
        serde_json::json!([
            section("11111", "CS", "2500", 540, 600),
            section("22222", "CS", "2500", 660, 720)
        ]),
    )
    .catalog;
    let key = CourseKey::parse("CS 2500").unwrap();
    catalog::apply_course_refresh(
        &mut catalog,
        &key,
        &[BannerSection {
            course_reference_number: "11111".into(),
            course_number: "2500".into(),
            subject: "CS".into(),
            course_title: Some("Fundamentals of Computer Science 1".into()),
            ..BannerSection::default()
        }],
        1.0,
    );
    assert!(!catalog::apply_course_refresh(&mut catalog, &key, &[], 2.0));
    assert_eq!(catalog.sections_updated_at, 1.0);
    let crns: HashSet<_> = catalog
        .sections
        .iter()
        .map(|section| section.crn.as_str())
        .collect();
    assert_eq!(crns, HashSet::from(["11111"]));
}

#[test]
fn live_sections_update_open_seat_search_and_schedule_inputs() {
    use termorganize_core::catalog::{BannerFaculty, BannerMeetingFaculty};
    use termorganize_core::search::{self, SearchFilters, SearchQuery};

    let catalog = index(
        serde_json::json!([course("CS", "2500", "Fundamentals 1", 4.0, false)]),
        serde_json::json!([
            section("11111", "CS", "2500", 540, 600),
            section("22222", "CS", "2510", 660, 720),
        ]),
    );
    let key = CourseKey::parse("CS 2500").unwrap();
    let query = SearchQuery {
        filters: SearchFilters {
            open_seats_only: true,
            ..SearchFilters::default()
        },
        ..SearchQuery::default()
    };
    assert!(search::search(&query, &catalog).results.is_empty());

    let fresh = [BannerSection {
        course_reference_number: "33333".into(),
        course_number: "2500".into(),
        subject: "CS".into(),
        seats_available: Some(3),
        wait_available: Some(2),
        meetings_faculty: Some(vec![BannerMeetingFaculty {
            faculty: Some(vec![BannerFaculty {
                display_name: Some("Sample Instructor".into()),
                email_address: Some(
                    "instructor@northeastern.edu instructor@neu.edu instructor@example.invalid"
                        .into(),
                ),
                ..BannerFaculty::default()
            }]),
            ..BannerMeetingFaculty::default()
        }]),
        ..BannerSection::default()
    }];
    let mut update = catalog.catalog.clone();
    assert!(catalog::apply_course_refresh(
        &mut update,
        &key,
        &fresh,
        1.0
    ));
    let updated = catalog.with_course_refresh(&key, update.clone()).unwrap();
    let results = search::search(&query, &updated).results;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].course.key(), key);
    assert!(!updated.sections_by_crn.contains_key("11111"));
    assert!(updated.sections_by_crn.contains_key("22222"));

    let plan = plan_with(&["CS 2500"], &[]);
    let inputs = schedule::inputs_for(&plan, &updated);
    let sections = &inputs[0].sections;
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].crn, "33333");
    assert_eq!(sections[0].seats_remaining, 3);
    assert_eq!(sections[0].waitlist_remaining, 2);
    assert_eq!(
        sections[0].instructors.as_ref().unwrap()[0]
            .email
            .as_deref(),
        Some("instructor@northeastern.edu instructor@neu.edu")
    );

    let mut empty = update.clone();
    empty.sections.retain(|section| section.course_key() != key);
    assert!(catalog.with_course_refresh(&key, empty).is_none());
    update.term.code = "202730".into();
    assert!(catalog.with_course_refresh(&key, update).is_none());
    assert!(catalog.sections_by_crn.contains_key("11111"));
}

#[test]
fn autofill_keeps_each_pinned_topic() {
    let catalog = index(
        serde_json::json!([course("CS", "5976", "Special Topics", 4.0, true)]),
        serde_json::json!([
            section("44444", "CS", "5976", 540, 600),
            section("55555", "CS", "5976", 660, 720)
        ]),
    );
    let mut plan = DegreePlan {
        name: "Degree".into(),
        ..DegreePlan::default()
    };
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    let mut first =
        DegreePlanCourse::catalog(CourseKey::parse("CS 5976").unwrap(), "Networks", 4.0);
    first.crn = Some("44444".into());
    let mut second =
        DegreePlanCourse::catalog(CourseKey::parse("CS 5976").unwrap(), "Graphics", 4.0);
    second.crn = Some("55555".into());
    term.courses = vec![first, second];
    plan.terms = vec![term];
    let suggestions = planlogic::schedule_suggestions(
        &catalog.catalog.term,
        &[plan],
        &[],
        None,
        &HashSet::new(),
        Some(&catalog),
    );
    assert_eq!(suggestions[0].courses.len(), 2);
    assert_eq!(
        suggestions[0].crns,
        vec![Some("44444".into()), Some("55555".into())]
    );

    let mut plain = DegreePlan {
        name: "Plain".into(),
        ..DegreePlan::default()
    };
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    term.courses = vec![
        DegreePlanCourse::catalog(CourseKey::parse("CS 2500").unwrap(), "Fundamentals", 4.0),
        DegreePlanCourse::catalog(CourseKey::parse("CS 2500").unwrap(), "Fundamentals", 4.0),
    ];
    plain.terms = vec![term];
    let catalog = index(
        serde_json::json!([course("CS", "2500", "Fundamentals 1", 4.0, false)]),
        serde_json::json!([section("11111", "CS", "2500", 540, 600)]),
    );
    let suggestions = planlogic::schedule_suggestions(
        &catalog.catalog.term,
        &[plain],
        &[],
        None,
        &HashSet::new(),
        Some(&catalog),
    );
    assert_eq!(suggestions[0].courses.len(), 2);
    assert_eq!(suggestions[0].crns, vec![None, None]);
}

#[test]
fn a_missing_pinned_crn_stays_locked() {
    let catalog = index(
        serde_json::json!([
            course(
                "CS",
                "2500",
                "Fundamentals of Computer Science 1",
                4.0,
                false
            ),
            course("MATH", "1341", "Calculus 1", 4.0, false),
        ]),
        serde_json::json!([
            section("11111", "CS", "2500", 540, 600),
            section("22222", "CS", "2500", 660, 720),
            section("33333", "MATH", "1341", 780, 840),
        ]),
    );
    let mut plan = plan_with(&["CS 2500"], &["99999"]);
    plan.courses[0].pinned_crn = Some("99999".into());
    let inputs = schedule::inputs_for(&plan, &catalog);
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].sections.is_empty());
    assert_eq!(inputs[0].unavailable_pin.as_deref(), Some("99999"));
    let result = schedule::generate(
        &inputs,
        &ScheduleFilters::default(),
        &SchedulePreferences::default(),
        ScheduleSort::Best,
        &Limits::default(),
    );
    assert!(result.schedules.is_empty());
    let reasons = schedule::no_results_reasons(&result.diagnostics, "Fall 2026");
    assert_eq!(reasons[0].title, "CS 2500 is unavailable");
    assert_eq!(
        reasons[0].detail.as_deref(),
        Some(
            "CRN 99999 is no longer in the Fall 2026 catalog. Another section was not substituted."
        )
    );
    let analysis = schedule::analyze_blockers(
        &inputs,
        &ScheduleFilters::default(),
        &SchedulePreferences::default(),
        Some(&result.diagnostics),
        1.0,
        4,
    );
    assert_eq!(
        analysis.unavailable,
        vec![CourseKey::parse("CS 2500").unwrap()]
    );
    assert!(analysis.not_offered.is_empty());

    let mut saved = plan_with(&["CS 2500"], &["99999"]);
    let inputs = schedule::inputs_for(&saved, &catalog);
    assert!(inputs[0].sections.is_empty());
    assert_eq!(inputs[0].unavailable_pin.as_deref(), Some("99999"));

    saved.courses[0].pinned_crn = Some("33333".into());
    let inputs = schedule::inputs_for(&saved, &catalog);
    assert!(inputs[0].sections.is_empty());
    assert_eq!(inputs[0].unavailable_pin.as_deref(), Some("33333"));
}
