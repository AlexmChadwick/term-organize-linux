// SPDX-License-Identifier: AGPL-3.0-only
//! New Degree Plan uses local schedules without editing the plans it copies.

use serde_json::json;
use termorganize_core::calendar::approximate_window;
use termorganize_core::index::CatalogIndex;
use termorganize_core::planlogic::{
    degree_plan_sources, new_degree_plan_draft_at, unique_plan_name,
};
use termorganize_core::*;
use uuid::Uuid;

fn primary(term: &str) -> SchedulePlan {
    let mut data = UserData::default();
    let id = data.create_plan("My Schedule", term).id;
    data.add_course(CourseKey::parse("CS 4973").unwrap(), id);
    data.plans.remove(0)
}

fn catalog() -> CatalogIndex {
    CatalogIndex::build(serde_json::from_value(json!({
        "version": 1, "term": {"code":"202730","bannerDescription":"Spring 2027"},
        "courses": [
            {"subject":"CS","number":"4973","title":"Seminar","minCredits":1,"maxCredits":8,"creditHours":3}
        ],
        "sections": [
            {"subject":"CS","number":"4973","crn":"11111","creditHourLow":1,"creditHourHigh":2,"creditHours":2},
            {"subject":"CS","number":"4973","crn":"22222","creditHours":0.5},
            {"subject":"CS","number":"3000","crn":"33333","creditHours":4}
        ],
        "subjects":[], "attributes":[], "campuses":[]
    })).unwrap())
}

#[test]
fn primary_then_latest_and_first_free_name() {
    let mut plans = [
        DegreePlan {
            name: " New plan ".into(),
            updated_at: Some("2026-01-01".into()),
            ..Default::default()
        },
        DegreePlan {
            name: "NEW PLAN 2".into(),
            updated_at: Some("2026-03-01".into()),
            ..Default::default()
        },
        DegreePlan {
            name: "New Plan 4".into(),
            updated_at: Some("2026-02-01".into()),
            ..Default::default()
        },
    ];
    assert_eq!(degree_plan_sources(&plans)[0].id, plans[1].id);
    plans[0].is_primary = true;
    assert_eq!(
        degree_plan_sources(&plans),
        [&plans[0], &plans[1], &plans[2]]
    );
    let names = plans.iter().map(|p| p.name.as_str());
    assert_eq!(unique_plan_name(" New Plan ", names), "New Plan 3");
    assert_eq!(unique_plan_name(" Étude ", ["ÉTUDE"]), "Étude 2");
}

#[test]
fn copy_keeps_academic_choices_and_redirects_a_row_substitution() {
    let key = CourseKey::parse("CS 4973").unwrap();
    let mut term = DegreePlanTerm::new(PlanSeason::Spring, 2027);
    term.courses
        .push(DegreePlanCourse::catalog(key.clone(), "Seminar", 3.0));
    let source = DegreePlan {
        program: Some("CS".into()),
        catalog_year: Some(2026),
        concentration_id: Some("systems".into()),
        catalog_program_path: Some("cs/".into()),
        catalog_program_title: Some("Computer Science".into()),
        student_name: Some("REDACTED".into()),
        student_id: Some("REDACTED".into()),
        imported_from: Some("import.pdf".into()),
        printed_at: Some("2026-01-01".into()),
        completed: vec![DegreePlanCourse::other("Transfer", "Elective", 2.0)],
        substitutions: vec![RequirementSubstitution {
            id: Uuid::new_v4(),
            rule_id: "r".into(),
            rule_title: "Elective".into(),
            change: SubstitutionChange::count_row(key.clone(), term.courses[0].id),
            note: String::new(),
            approved_on: None,
            created_at: None,
        }],
        course_equivalences: vec![CourseEquivalence {
            id: Uuid::new_v4(),
            course: key.clone(),
            counts_as: CourseKey::parse("CS 4999").unwrap(),
            note: String::new(),
        }],
        terms: vec![term],
        is_primary: true,
        ..Default::default()
    };
    let draft = new_degree_plan_draft_at("Copy", Some(&source), &[], 0.0, |_| None);
    assert_ne!(draft.id, source.id);
    assert!(!draft.is_primary);
    assert_eq!(draft.name, "Copy");
    assert_eq!(draft.program, source.program);
    assert_eq!(draft.catalog_year, source.catalog_year);
    assert_eq!(draft.catalog_program_path, source.catalog_program_path);
    assert_eq!(draft.catalog_program_title, source.catalog_program_title);
    assert_eq!(draft.concentration_id, source.concentration_id);
    assert!(draft.student_name.is_none() && draft.student_id.is_none());
    assert!(draft.imported_from.is_none() && draft.printed_at.is_none());
    assert_ne!(draft.completed[0].id, source.completed[0].id);
    assert_ne!(draft.terms[0].id, source.terms[0].id);
    let copied = draft.terms[0].courses[0].id;
    assert_ne!(copied, source.terms[0].courses[0].id);
    assert_ne!(
        draft.course_equivalences[0].id,
        source.course_equivalences[0].id
    );
    assert_ne!(draft.substitutions[0].id, source.substitutions[0].id);
    assert_eq!(
        draft.substitutions[0].change,
        SubstitutionChange::count_row(key, copied)
    );
}

#[test]
fn only_nonempty_primary_schedules_through_the_last_second_of_term() {
    let mut alternative = primary("202740");
    alternative.is_primary = false;
    let mut empty = primary("202750");
    empty.courses.clear();
    let plans = [
        primary("202730"),
        alternative,
        empty,
        primary("202710"),
        primary("bad"),
    ];
    let (_, end) = approximate_window("202710").unwrap();
    let at_end = new_degree_plan_draft_at("Plan", None, &plans, end, |_| None);
    assert_eq!(
        at_end.terms.iter().map(|t| t.name()).collect::<Vec<_>>(),
        ["Fall 2026", "Spring 2027"]
    );
    let after = new_degree_plan_draft_at("Plan", None, &plans, end + 1.0, |code| {
        assert_eq!(code, "202730");
        None
    });
    assert_eq!(after.terms.len(), 1);
    let row = &after.terms[0].courses[0];
    assert_eq!(row.title, "CS 4973");
    assert_eq!(row.credits, 4.0);
}

#[test]
fn only_a_unique_selection_in_the_right_term_can_supply_a_missing_pin() {
    let index = catalog();
    let copy = |plan: &SchedulePlan| {
        new_degree_plan_draft_at("Plan", None, std::slice::from_ref(plan), 0.0, |_| {
            Some(&index)
        })
        .terms
        .remove(0)
        .courses
    };
    let mut plan = primary("202730");
    plan.selected_crns = vec!["33333".into(), "11111".into()];
    let rows = copy(&plan);
    assert_eq!(rows[0].crn.as_deref(), Some("11111"));
    assert_eq!(rows[0].title, "Seminar");
    assert_eq!(rows[0].credits, 2.0);
    plan.courses[0].credits = Some(7.0);
    assert_eq!(copy(&plan)[0].credits, 2.0);
    plan.courses[0].credits = None;
    plan.selected_crns.push("22222".into());
    assert_eq!(copy(&plan)[0].crn, None);
    assert_eq!(copy(&plan)[0].credits, 3.0);
    plan.selected_crns.pop();
    let mut sibling = plan.courses[0].clone();
    sibling.id = Uuid::new_v4();
    sibling.pinned_crn = Some("22222".into());
    plan.courses.push(sibling);
    let rows = copy(&plan);
    assert_eq!(rows[0].crn, None);
    assert_eq!(rows[1].crn.as_deref(), Some("22222"));
    assert_eq!(rows[1].credits, 0.5);
    plan.courses.pop();
    plan.term_code = "202710".into();
    let rows = copy(&plan);
    assert_eq!(rows[0].crn, None);
    assert_eq!(rows[0].credits, 4.0);
}

#[test]
fn explicit_credits_update_one_matching_semester_row_before_completed_courses() {
    let index = catalog();
    let mut plan = primary("202730");
    plan.courses[0].credits = Some(7.0);
    let row = DegreePlanCourse::catalog(plan.courses[0].key.clone(), "Seminar", 1.0);
    let mut term = DegreePlanTerm::new(PlanSeason::Spring, 2027);
    term.courses.push(row.clone());
    let source = DegreePlan {
        completed: vec![DegreePlanCourse {
            id: Uuid::new_v4(),
            ..row
        }],
        terms: vec![term],
        ..Default::default()
    };
    let draft = new_degree_plan_draft_at("Plan", Some(&source), &[plan], 0.0, |_| Some(&index));
    assert_eq!(draft.terms[0].credits(), 7.0);
    assert_eq!(draft.completed_credits(), 1.0);
    assert_eq!(source.terms[0].credits(), 1.0);
}

#[test]
fn importing_multiple_terms_keeps_one_primary_in_each() {
    let data = UserData {
        plans: vec![primary("202710"), primary("202730"), primary("202710")],
        ..Default::default()
    };
    let loaded = store::import_json(&store::export_json(&data, false));
    assert!(loaded.plans[0].is_primary);
    assert!(loaded.plans[1].is_primary);
    assert!(!loaded.plans[2].is_primary);
    let draft = new_degree_plan_draft_at("Plan", None, &loaded.plans, 0.0, |_| None);
    assert_eq!(draft.terms.len(), 2);
    assert_eq!(draft.terms[0].courses.len(), 1);
    assert_eq!(draft.terms[1].courses.len(), 1);
}

#[test]
fn older_saves_regain_a_primary_in_each_term() {
    let mut plans = vec![
        primary("202710"),
        primary("202730"),
        primary("202740"),
        primary("202740"),
        primary("202740"),
    ];
    // The previous store cleared every flag after the first. The user then chose a later summer one.
    plans[1].is_primary = false;
    plans[2].is_primary = false;
    let ids: Vec<_> = plans.iter().map(|p| p.id).collect();
    let dir = std::env::temp_dir().join(format!("old-primary-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let old = UserData {
        plans,
        ..Default::default()
    };
    std::fs::write(dir.join("user.json"), serde_json::to_vec(&old).unwrap()).unwrap();
    let loaded = store::load_user_checked(&dir).unwrap();
    store::save_user(&dir, &loaded).unwrap();
    let reloaded = store::load_user_checked(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    for data in [&loaded, &reloaded] {
        let kept: Vec<_> = data.plans.iter().filter(|p| p.is_primary).collect();
        assert_eq!(
            kept.iter().map(|p| p.id).collect::<Vec<_>>(),
            [ids[0], ids[1], ids[3]]
        );
    }
    let (_, fall_end) = approximate_window("202710").unwrap();
    let draft = new_degree_plan_draft_at("Plan", None, &reloaded.plans, fall_end + 1.0, |_| None);
    let names: Vec<_> = draft.terms.iter().map(|t| t.name()).collect();
    assert_eq!(names, ["Spring 2027", "Summer Session A 2027"]);
    assert!(draft.terms.iter().all(|t| t.courses.len() == 1));
}

#[test]
fn filling_an_open_row_keeps_credits_in_the_section_range() {
    let index = catalog();
    let mut plan = primary("202730");
    plan.selected_crns = vec!["11111".into()];
    let fill = |plan: &SchedulePlan, credits: f64| {
        let row = DegreePlanCourse::catalog(plan.courses[0].key.clone(), "Seminar", credits);
        let mut done = row.clone();
        done.id = Uuid::new_v4();
        let mut term = DegreePlanTerm::new(PlanSeason::Spring, 2027);
        term.courses.push(row);
        let source = DegreePlan {
            completed: vec![done],
            terms: vec![term],
            ..Default::default()
        };
        let before = source.clone();
        let draft = new_degree_plan_draft_at(
            "Plan",
            Some(&source),
            std::slice::from_ref(plan),
            0.0,
            |_| Some(&index),
        );
        assert_eq!(source, before);
        assert_eq!(draft.completed_credits(), credits);
        assert_eq!(draft.completed[0].crn, None);
        assert_eq!(draft.terms[0].courses.len(), 1);
        assert_eq!(draft.terms[0].courses[0].crn.as_deref(), Some("11111"));
        draft.terms[0].credits()
    };
    assert_eq!(fill(&plan, 4.0), 2.0);
    assert_eq!(fill(&plan, 1.0), 1.0);
    assert_eq!(fill(&plan, 1.5), 1.5);
    plan.courses[0].credits = Some(1.0);
    assert_eq!(fill(&plan, 4.0), 1.0);
}

#[test]
fn latest_plan_compares_iso_and_unix_dates() {
    let plan = |date: Option<&str>| DegreePlan {
        updated_at: date.map(str::to_string),
        ..Default::default()
    };
    let mut plans = [
        plan(None),
        plan(Some("2026-02-30T00:00:00Z")),
        plan(Some("2026-03-00")),
        plan(Some("2025-06-01T00:00:00Z")),
        // 2026-01-01 as older app versions wrote it.
        plan(Some("1767225600.25")),
        plan(Some("2026-02-01T00:00:00Z")),
    ];
    let order = |plans: &[DegreePlan]| -> Vec<Uuid> {
        degree_plan_sources(plans).iter().map(|p| p.id).collect()
    };
    let ids: Vec<_> = plans.iter().map(|p| p.id).collect();
    assert_eq!(
        order(&plans),
        [ids[5], ids[4], ids[3], ids[0], ids[1], ids[2]]
    );
    plans[3].mark_updated(1_772_323_200.0);
    assert_eq!(plans[3].updated_at.as_deref(), Some("2026-03-01T00:00:00Z"));
    assert_eq!(order(&plans)[0], ids[3]);
}
