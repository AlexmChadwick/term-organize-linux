//! Stage manual additions and Autofill on a copy of the selected schedule.
use super::*;

pub(super) fn append(plan: &mut SchedulePlan, course: &Course, crn: Option<&str>) -> bool {
    let key = course.key();
    let existing = plan
        .courses
        .iter()
        .filter(|row| row.key == key)
        .map(|row| row.pinned_crn.as_deref());
    if !planlogic::repeated_course_allowed(existing, crn) {
        return false;
    }
    let pin = planlogic::chosen_crn(crn).map(str::to_owned);
    plan.courses.push(PlanCourse {
        id: Uuid::new_v4(),
        key,
        is_required: true,
        excluded_crns: HashSet::new(),
        color_index: plan.next_color_index(),
        pinned_crn: pin.clone(),
        degree_row_id: None,
        credits: course
            .is_variable_credit()
            .then_some(course.default_credits()),
    });
    if let Some(pin) = pin {
        if !plan.selected_crns.contains(&pin) {
            plan.selected_crns.push(pin);
        }
    }
    true
}

pub(super) fn autofill(plan: &mut SchedulePlan, data: &UserData, index: &CatalogIndex) -> usize {
    let already = plan.courses.iter().map(|row| row.key.clone()).collect();
    let suggestions = planlogic::schedule_suggestions(
        &index.catalog.term,
        &data.degree_plans,
        &data.plans,
        Some(plan.id),
        &already,
        Some(index),
    );
    let before = plan.courses.len();
    for suggestion in suggestions {
        for (key, crn) in suggestion.courses.iter().zip(&suggestion.crns) {
            if let Some(course) = index.course(key) {
                append(plan, course, crn.as_deref());
            }
        }
        // Use only the first suggestion with courses we can actually add.
        if plan.courses.len() > before {
            break;
        }
    }
    plan.courses.len() - before
}

pub(super) fn summary(added: usize) -> String {
    match added {
        0 => "No new courses to add for this term.".into(),
        1 => "Added 1 course to this schedule.".into(),
        _ => format!("Added {added} courses to this schedule."),
    }
}

pub(super) fn save(shell: &Shell, state: &mut State, mut plan: SchedulePlan) -> bool {
    plan.updated_at = now_secs();
    let id = plan.id;
    let previous = if let Some(current) = state.data.plans.iter_mut().find(|p| p.id == id) {
        Some(std::mem::replace(current, plan))
    } else {
        state.data.add_schedule(plan);
        None
    };
    if !shell.persist(state) {
        // A retry should not see the unsaved rows as duplicates.
        if let Some(previous) = previous {
            state.data.update_plan(id, |plan| *plan = previous);
        } else {
            state.data.plans.retain(|plan| plan.id != id);
        }
        return false;
    }
    state.plan = Some(id);
    state.generated.clear();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;
    use termorganize_core::archive;

    static INDEX: LazyLock<CatalogIndex> = LazyLock::new(|| {
        let path = archive::bundled_catalog_path_for("202710").unwrap();
        CatalogIndex::build(archive::read(&path).unwrap())
    });

    #[test]
    fn autofill_skips_planned_keys_and_counts_only_inserted_rows() {
        let mut data = UserData::default();
        let mut plan = data.create_plan("Fall", "202710");
        let courses = INDEX
            .courses
            .iter()
            .filter(|course| INDEX.sections_for(&course.key()).len() >= 2)
            .take(3)
            .collect::<Vec<_>>();
        let existing = INDEX.sections_for(&courses[0].key());
        assert!(append(&mut plan, courses[0], Some(&existing[0].crn)));
        let original = plan.courses[0].clone();

        // Even a different section of an existing key must be excluded before
        // Autofill applies the normal rule allowing distinct pinned sections.
        let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
        for course in &courses {
            let mut row = DegreePlanCourse::catalog(course.key(), "", 4.0);
            row.crn = Some(INDEX.sections_for(&course.key())[1].crn.clone());
            term.courses.push(row);
        }
        let first_new_pin = term.courses[1].crn.clone().unwrap();
        term.courses.push(term.courses[1].clone());
        data.degree_plans.push(DegreePlan {
            terms: vec![term],
            ..DegreePlan::default()
        });

        let added = autofill(&mut plan, &data, &INDEX);
        assert_eq!(summary(added), "Added 2 courses to this schedule.");
        assert_eq!(plan.courses.len(), 3);
        assert_eq!(plan.courses[0], original);
        assert_eq!(plan.courses[1].key, courses[1].key());
        assert_eq!(plan.courses[1].pinned_crn.as_ref(), Some(&first_new_pin));
        assert_eq!(plan.selected_crns[1], first_new_pin);
        assert_eq!(plan.courses[2].key, courses[2].key());

        let filled = plan.clone();
        let added = autofill(&mut plan, &data, &INDEX);
        assert_eq!(summary(added), "No new courses to add for this term.");
        assert_eq!(plan, filled);
        assert!(!append(&mut plan, courses[1], None));
    }

    #[test]
    fn autofill_copies_only_missing_courses_from_a_sibling_schedule() {
        let mut data = UserData::default();
        let sibling = data.create_plan("Other", "202710");
        let mut plan = data.create_plan("Current", "202710");
        let first = INDEX.courses[0].key();
        let second = INDEX.courses[1].key();
        assert!(data.add_course(first.clone(), sibling.id));
        assert!(data.add_course(second.clone(), sibling.id));
        assert!(append(&mut plan, INDEX.course(&first).unwrap(), None));
        let added = autofill(&mut plan, &data, &INDEX);
        assert_eq!(summary(added), "Added 1 course to this schedule.");
        assert_eq!(plan.courses.len(), 2);
        assert_eq!(plan.courses[1].key, second);
        assert_eq!(autofill(&mut plan, &data, &INDEX), 0);
    }
}
