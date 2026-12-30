//! Prerequisite checks, credit totals, and schedule autofill.
//!
//! Port of `DegreePlanLogic.swift`. Placement tests are treated as met, because a plan
//! does not record them. A course counts as taken when an equivalent was.

use crate::equivalences::CourseEquivalences;
use crate::index::CatalogIndex;
use crate::model::*;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrereqStatus {
    Met,
    Missing(String),
    Unknown,
}

pub fn courses_before(plan: &DegreePlan, term_index: usize) -> HashSet<CourseKey> {
    let mut keys = plan.completed_keys();
    for term in plan.terms.iter().take(term_index) {
        keys.extend(term.courses.iter().filter_map(|c| c.key.clone()));
    }
    keys.into_iter().collect()
}

pub fn prerequisite_status(
    key: &CourseKey,
    term_index: usize,
    plan: &DegreePlan,
    catalog: Option<&CatalogIndex>,
    lookup: Option<&dyn Fn(&CourseKey) -> Option<Option<Requisite>>>,
    equivalences: &CourseEquivalences,
) -> PrereqStatus {
    let taken = courses_before(plan, term_index);
    let counting = equivalences.merging(&CourseEquivalences::from_declarations(
        &plan.course_equivalences,
    ));
    if let Some(listed) = catalog.and_then(|c| c.course(key)) {
        if listed.details_loaded {
            return status(listed.prereqs.as_ref(), &taken, &counting);
        }
    }
    if let Some(lookup) = lookup {
        if let Some(known) = lookup(key) {
            return status(known.as_ref(), &taken, &counting);
        }
    }
    PrereqStatus::Unknown
}

pub fn status(
    requisite: Option<&Requisite>,
    taken: &HashSet<CourseKey>,
    equivalences: &CourseEquivalences,
) -> PrereqStatus {
    let Some(requisite) = requisite else {
        return PrereqStatus::Met;
    };
    match unmet_summary(requisite, taken, equivalences) {
        None => PrereqStatus::Met,
        Some(text) => PrereqStatus::Missing(text),
    }
}

pub fn unmet_summary(
    requisite: &Requisite,
    taken: &HashSet<CourseKey>,
    equivalences: &CourseEquivalences,
) -> Option<String> {
    unmet(requisite, &equivalences.expand(taken))
}

pub fn missing_count(
    requisite: &Requisite,
    taken: &HashSet<CourseKey>,
    equivalences: &CourseEquivalences,
) -> i32 {
    count(requisite, &equivalences.expand(taken))
}

fn unmet(requisite: &Requisite, covered: &HashSet<CourseKey>) -> Option<String> {
    match requisite {
        Requisite::Course(key) => {
            if covered.contains(key) {
                None
            } else {
                Some(key.to_string())
            }
        }
        Requisite::Test { .. } => None,
        Requisite::And(items) => {
            let parts = unique(items.iter().filter_map(|i| unmet(i, covered)).collect());
            match parts.len() {
                0 | 1 => parts.into_iter().next(),
                2 | 3 => Some(
                    parts
                        .iter()
                        .map(|p| parenthesized(p))
                        .collect::<Vec<_>>()
                        .join(" and "),
                ),
                _ => Some(format!(
                    "{} and {} more",
                    parts
                        .iter()
                        .take(2)
                        .map(|p| parenthesized(p))
                        .collect::<Vec<_>>()
                        .join(", "),
                    parts.len() - 2
                )),
            }
        }
        Requisite::Or(items) => {
            if items.iter().any(|i| unmet(i, covered).is_none()) {
                return None;
            }
            let courses: Vec<CourseKey> = items
                .iter()
                .filter_map(|i| match i {
                    Requisite::Course(k) => Some(k.clone()),
                    _ => None,
                })
                .collect();
            if courses.len() == items.len() {
                let names = unique(courses.iter().map(|k| k.to_string()).collect());
                return Some(if names.len() <= 3 {
                    names.join(" or ")
                } else {
                    format!("{}, {} or {} others", names[0], names[1], names.len() - 2)
                });
            }
            let best = items.iter().min_by_key(|i| count(i, covered))?;
            let text = unmet(best, covered)?;
            Some(format!("{} or another option", parenthesized(&text)))
        }
    }
}

fn count(requisite: &Requisite, covered: &HashSet<CourseKey>) -> i32 {
    match requisite {
        Requisite::Course(key) => {
            if covered.contains(key) {
                0
            } else {
                1
            }
        }
        Requisite::Test { .. } => 0,
        Requisite::And(items) => items.iter().map(|i| count(i, covered)).sum(),
        Requisite::Or(items) => items.iter().map(|i| count(i, covered)).min().unwrap_or(0),
    }
}

fn parenthesized(text: &str) -> String {
    if text.contains(" or ") || text.contains(" and ") || text.ends_with(" more") {
        format!("({text})")
    } else {
        text.to_string()
    }
}

fn unique(texts: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    texts
        .into_iter()
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

/// A non-empty CRN the user chose. Blank strings are not a choice.
pub fn chosen_crn(crn: Option<&str>) -> Option<&str> {
    crn.map(str::trim).filter(|text| !text.is_empty())
}

/// Both entries name a section, and the sections are different.
pub fn distinct_chosen_crns(left: Option<&str>, right: Option<&str>) -> bool {
    match (chosen_crn(left), chosen_crn(right)) {
        (Some(left), Some(right)) => left != right,
        _ => false,
    }
}

pub fn same_chosen_crn(left: Option<&str>, right: Option<&str>) -> bool {
    match (chosen_crn(left), chosen_crn(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Another copy of a course is allowed only when every copy, including the new
/// one, has its own manually chosen CRN and those CRNs differ.
pub fn repeated_course_allowed<'a>(
    existing: impl IntoIterator<Item = Option<&'a str>>,
    incoming: Option<&str>,
) -> bool {
    let existing: Vec<Option<&str>> = existing.into_iter().collect();
    if existing.is_empty() {
        return true;
    }
    let Some(incoming) = chosen_crn(incoming) else {
        return false;
    };
    if existing
        .iter()
        .any(|crn| chosen_crn(*crn) == Some(incoming))
    {
        return false;
    }
    existing.iter().all(|crn| chosen_crn(*crn).is_some())
}

fn repeats_course(key: &CourseKey, earlier: &DegreePlanCourse, course: &DegreePlanCourse) -> bool {
    if earlier.key.as_ref() != Some(key) {
        return false;
    }
    if same_chosen_crn(earlier.crn.as_deref(), course.crn.as_deref()) {
        return true;
    }
    if distinct_chosen_crns(earlier.crn.as_deref(), course.crn.as_deref()) {
        return false;
    }
    !counts_separately(earlier, course)
}

pub fn duplicate_keys(plan: &DegreePlan) -> HashSet<CourseKey> {
    let planned: Vec<&DegreePlanCourse> =
        plan.terms.iter().flat_map(|t| t.courses.iter()).collect();
    let mut duplicates = HashSet::new();
    for (index, course) in planned.iter().enumerate() {
        let Some(key) = &course.key else { continue };
        let repeats_planned = planned[..index]
            .iter()
            .any(|other| repeats_course(key, other, course));
        let repeats_completed = plan
            .completed
            .iter()
            .any(|other| repeats_course(key, other, course));
        if repeats_planned || repeats_completed {
            duplicates.insert(key.clone());
        }
    }
    for (index, course) in plan.completed.iter().enumerate() {
        let Some(key) = &course.key else { continue };
        if plan.completed[..index]
            .iter()
            .any(|other| repeats_course(key, other, course))
        {
            duplicates.insert(key.clone());
        }
    }
    duplicates
}

/// Header when one or more course numbers are repeated. Every copy still counts.
pub fn duplicate_plan_notice(count: usize) -> String {
    if count == 1 {
        "1 course appears more than once in this plan. Each copy still counts.".into()
    } else {
        format!("{count} courses appear more than once in this plan. Each copy still counts.")
    }
}

/// Toast when a course already on the plan is added again.
pub fn already_in_plan_notice(term_name: &str) -> String {
    format!("Already in {term_name}. Adding it again keeps both copies.")
}

/// One repeated course, for `validation.duplicates`.
pub fn duplicate_copy_notice(key: &CourseKey) -> String {
    format!("{key} appears more than once. Each copy still counts.")
}

fn counts_separately(a: &DegreePlanCourse, b: &DegreePlanCourse) -> bool {
    crate::degree_audit::counts_separately(&a.title, a.credits, &b.title, b.credits)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleSuggestion {
    pub plan_name: String,
    pub semester: Option<String>,
    pub title: String,
    pub detail: String,
    pub is_exact_term: bool,
    pub courses: Vec<CourseKey>,
    /// Chosen section for each course, when the degree plan has one.
    pub crns: Vec<Option<String>>,
    pub unavailable: Vec<CourseKey>,
}

pub fn month_index_of(term: &Term) -> i32 {
    let season = match term.season() {
        Season::Winter => PlanSeason::Winter,
        Season::Spring => PlanSeason::Spring,
        Season::Summer1 => PlanSeason::SummerA,
        Season::SummerFull => PlanSeason::SummerFull,
        Season::Summer2 => PlanSeason::SummerB,
        Season::Fall => PlanSeason::Fall,
    };
    term.calendar_year() * 12 + season.start_month() - 1
}

pub fn schedule_suggestions(
    term: &Term,
    degree_plans: &[DegreePlan],
    schedule_plans: &[SchedulePlan],
    excluding_plan: Option<Uuid>,
    already: &HashSet<CourseKey>,
    index: Option<&CatalogIndex>,
) -> Vec<ScheduleSuggestion> {
    let target = month_index_of(term);
    let plans = degree_plan_sources(degree_plans);
    let mut exact = vec![];
    let mut closest = vec![];
    for plan in plans {
        let mut candidates = vec![];
        for plan_term in &plan.terms {
            let mut accepted: Vec<(CourseKey, Option<String>)> = Vec::new();
            for course in &plan_term.courses {
                let Some(key) = &course.key else { continue };
                if already.contains(key) {
                    continue;
                }
                accepted.push((key.clone(), course.crn.clone()));
            }
            if accepted.is_empty() {
                continue;
            }
            let distance = (plan_term.month_index() - target).abs();
            candidates.push((plan_term, accepted, distance));
        }
        let Some((plan_term, accepted, distance)) = candidates
            .into_iter()
            .min_by(|a, b| a.2.cmp(&b.2).then(b.0.sort_key().cmp(&a.0.sort_key())))
        else {
            continue;
        };
        let keys: Vec<CourseKey> = accepted.iter().map(|(key, _)| key.clone()).collect();
        let (offered, unavailable) = split_offered(&keys, term, index);
        let offered_crns: Vec<Option<String>> = accepted
            .iter()
            .filter(|(key, _)| offered.contains(key))
            .map(|(_, crn)| crn.clone())
            .collect();
        if offered.is_empty() && unavailable.is_empty() {
            continue;
        }
        let is_exact = plan_term.matches_term(term);
        let suggestion = ScheduleSuggestion {
            plan_name: plan.name.clone(),
            semester: Some(plan_term.short_name()),
            title: format!("From “{}” · {}", plan.name, plan_term.short_name()),
            detail: if is_exact {
                "Your plan for this term".into()
            } else if distance == 0 {
                "Planned for this time".into()
            } else {
                "Closest semester you planned".into()
            },
            is_exact_term: is_exact,
            courses: offered,
            crns: offered_crns,
            unavailable,
        };
        if is_exact {
            exact.push(suggestion);
        } else {
            closest.push(suggestion);
        }
    }
    let mut copies = vec![];
    let mut schedules: Vec<&SchedulePlan> = schedule_plans
        .iter()
        .filter(|p| {
            p.term_code == term.code && Some(p.id) != excluding_plan && !p.courses.is_empty()
        })
        .collect();
    schedules.sort_by(|a, b| {
        b.updated_at
            .partial_cmp(&a.updated_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for plan in schedules.into_iter().take(2) {
        let mut accepted: Vec<(CourseKey, Option<String>)> = Vec::new();
        for course in &plan.courses {
            let earlier = accepted
                .iter()
                .filter(|(prior, _)| prior == &course.key)
                .map(|(_, crn)| crn.as_deref())
                .chain(
                    already
                        .iter()
                        .filter(|prior| *prior == &course.key)
                        .map(|_| None),
                );
            let pin = course.pinned_crn.clone();
            if !repeated_course_allowed(earlier, pin.as_deref()) {
                continue;
            }
            accepted.push((course.key.clone(), pin));
        }
        if accepted.is_empty() {
            continue;
        }
        copies.push(ScheduleSuggestion {
            plan_name: plan.name.clone(),
            semester: None,
            title: format!("Copy “{}”", plan.name),
            detail: if plan.is_primary {
                "Your schedule for this term".into()
            } else {
                "Another schedule for this term".into()
            },
            is_exact_term: true,
            courses: accepted.iter().map(|(key, _)| key.clone()).collect(),
            crns: accepted.into_iter().map(|(_, crn)| crn).collect(),
            unavailable: vec![],
        });
    }
    exact.extend(copies);
    exact.extend(closest);
    exact
}

fn split_offered(
    keys: &[CourseKey],
    term: &Term,
    index: Option<&CatalogIndex>,
) -> (Vec<CourseKey>, Vec<CourseKey>) {
    let Some(index) = index else {
        return (keys.to_vec(), vec![]);
    };
    if index.catalog.term.code != term.code {
        return (keys.to_vec(), vec![]);
    }
    let mut offered = vec![];
    let mut unavailable = vec![];
    for key in keys {
        if index.sections_for(key).is_empty() {
            unavailable.push(key.clone());
        } else {
            offered.push(key.clone());
        }
    }
    (offered, unavailable)
}

/// Plans store ISO 8601 dates. Older app edits stored Unix seconds as text.
fn updated_instant(plan: &DegreePlan) -> f64 {
    plan.updated_at
        .as_deref()
        .and_then(|text| {
            let unix = text.trim().parse().ok().filter(|v: &f64| v.is_finite());
            unix.or_else(|| crate::sync::iso8601_to_unix(text))
        })
        .unwrap_or(f64::NEG_INFINITY)
}

/// Put the primary plan first, then the most recently updated alternatives.
pub fn degree_plan_sources(plans: &[DegreePlan]) -> Vec<&DegreePlan> {
    let mut sources: Vec<_> = plans.iter().collect();
    sources.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| updated_instant(b).total_cmp(&updated_instant(a)))
    });
    sources
}

/// The month-based entry point for callers without a catalog or an exact date.
pub fn new_degree_plan_draft(
    name: &str,
    source: Option<&DegreePlan>,
    schedule_plans: &[SchedulePlan],
    now_year: i32,
    now_month: u32,
) -> DegreePlan {
    let now = crate::calendar::unix_midnight_new_york(now_year, now_month, 1).unwrap_or_default();
    new_degree_plan_draft_at(name, source, schedule_plans, now, |_| None)
}

fn copy_degree_courses(source: &DegreePlan, draft: &mut DegreePlan) {
    // Copy academic choices only. The student fields and PDF metadata belong to the import.
    draft.program = source.program.clone();
    draft.catalog_year = source.catalog_year;
    draft.catalog_program_path = source.catalog_program_path.clone();
    draft.catalog_program_title = source.catalog_program_title.clone();
    draft.concentration_id = source.concentration_id.clone();
    draft.completed = source.completed.clone();
    draft.terms = source.terms.clone();
    let mut rows = HashMap::new();
    for term in &mut draft.terms {
        term.id = Uuid::new_v4();
    }
    for row in draft
        .completed
        .iter_mut()
        .chain(draft.terms.iter_mut().flat_map(|t| &mut t.courses))
    {
        let id = Uuid::new_v4();
        rows.insert(row.id, id);
        row.id = id;
    }
    draft.substitutions = source.substitutions.clone();
    for sub in &mut draft.substitutions {
        sub.id = Uuid::new_v4();
        if let SubstitutionChange::CountCourse(counted) = &mut sub.change {
            if let Some(id) = counted.row.and_then(|old| rows.get(&old)) {
                counted.row = Some(*id);
            }
        }
    }
    draft.course_equivalences = source.course_equivalences.clone();
    for item in &mut draft.course_equivalences {
        item.id = Uuid::new_v4();
    }
}

/// Only these schedules need a local catalog for the new-plan preview.
pub fn draft_schedules(plans: &[SchedulePlan], now: f64) -> impl Iterator<Item = &SchedulePlan> {
    plans.iter().filter(move |plan| {
        plan.is_primary
            && !plan.courses.is_empty()
            && plan.term_code.len() == 6
            && plan.term_code.bytes().all(|c| c.is_ascii_digit())
            && crate::calendar::approximate_window(&plan.term_code)
                .is_some_and(|(_, end)| now <= end)
    })
}

fn draft_crn<'a>(
    plan: &'a SchedulePlan,
    row: &'a PlanCourse,
    index: Option<&CatalogIndex>,
) -> Option<&'a str> {
    if let Some(pin) = chosen_crn(row.pinned_crn.as_deref()) {
        return Some(pin);
    }
    let index = index?;
    if plan
        .courses
        .iter()
        .any(|other| other.id != row.id && other.key == row.key)
    {
        return None;
    }
    let mut matches = plan
        .selected_crns
        .iter()
        .filter_map(|crn| chosen_crn(Some(crn)))
        .filter(|crn| {
            index
                .section_crn(crn)
                .is_some_and(|s| s.course_key() == row.key)
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn draft_credits(
    stored: Option<f64>,
    course: Option<&Course>,
    section: Option<&CourseSection>,
) -> f64 {
    let (low, high, default) = if let Some(s) = section.filter(|s| {
        s.credit_hour_low.is_some() || s.credit_hour_high.is_some() || s.credit_hours.is_some()
    }) {
        let low = s.credit_hour_low.or(s.credit_hours).unwrap_or_default();
        (low, s.credit_hour_high.unwrap_or(low), s.credit_hours)
    } else if let Some(c) = course {
        (c.min_credits, c.max_credits, c.credit_hours)
    } else {
        return stored.unwrap_or(4.0);
    };
    let (low, high) = (low.min(high), low.max(high));
    if let Some(valid) = stored.filter(|v| (low..=high).contains(v)) {
        return valid;
    }
    let value = stored
        .or_else(|| default.filter(|v| (low..=high).contains(v)))
        .unwrap_or(low);
    if low.ceil() > high.floor() && (value - high).abs() < (value - low).abs() {
        return high;
    }
    clamp_whole_credits(value, low, high)
}

/// Build a preview without changing the source plan or any schedule.
pub fn new_degree_plan_draft_at<'a>(
    name: &str,
    source: Option<&DegreePlan>,
    schedule_plans: &[SchedulePlan],
    now: f64,
    catalog: impl Fn(&str) -> Option<&'a CatalogIndex>,
) -> DegreePlan {
    let mut draft = DegreePlan {
        name: name.into(),
        ..DegreePlan::default()
    };
    if let Some(source) = source {
        copy_degree_courses(source, &mut draft);
    }
    for plan in draft_schedules(schedule_plans, now) {
        let term = Term {
            code: plan.term_code.clone(),
            banner_description: String::new(),
        };
        let index = catalog(&term.code).filter(|i| i.catalog.term.code == term.code);
        let season = match term.season() {
            Season::Winter => PlanSeason::Winter,
            Season::Spring => PlanSeason::Spring,
            Season::Summer1 => PlanSeason::SummerA,
            Season::SummerFull => PlanSeason::SummerFull,
            Season::Summer2 => PlanSeason::SummerB,
            Season::Fall => PlanSeason::Fall,
        };
        let year = term.calendar_year();
        let position = if let Some(i) = draft
            .terms
            .iter()
            .position(|t| t.season == season && t.year == year)
        {
            i
        } else {
            draft.terms.push(DegreePlanTerm::new(season, year));
            draft.terms.len() - 1
        };
        let mut claimed = HashSet::new();
        for row in &plan.courses {
            let pin = draft_crn(plan, row, index);
            let course = index.and_then(|i| i.course(&row.key));
            let section = pin
                .and_then(|crn| index?.section_crn(crn))
                .filter(|s| s.course_key() == row.key);
            let credits = draft_credits(row.credits, course, section);
            if let Some(id) = match_degree_row(&draft, position, &row.key, pin, &claimed) {
                claimed.insert(id);
                if let Some(pin) = pin {
                    fill_open_crn(&mut draft, position, id, pin, course, section);
                }
                if row.credits.is_some() {
                    set_degree_row_credits(&mut draft, id, credits);
                }
                continue;
            }
            let title = course
                .map(|c| crate::degree_format::export_title(&c.title))
                .unwrap_or_else(|| row.key.to_string());
            let mut added = DegreePlanCourse::catalog(row.key.clone(), title, credits);
            added.crn = pin.map(str::to_string);
            claimed.insert(added.id);
            draft.terms[position].courses.push(added);
        }
    }
    draft.sort_terms();
    draft
}

fn credits_phrase(value: f64) -> String {
    let number = credit_number(value);
    if (value - 1.0).abs() < 1e-9 {
        format!("{number} credit")
    } else {
        format!("{number} credits")
    }
}

fn courses_phrase(count: usize) -> String {
    if count == 1 {
        "1 course".into()
    } else {
        format!("{count} courses")
    }
}

pub fn completed_line(plan: &DegreePlan) -> String {
    if plan.completed.is_empty() {
        "No completed courses yet".into()
    } else {
        format!("{} completed", credits_phrase(plan.completed_credits()))
    }
}

/// Banner code of a semester at Northeastern (`202730` for Spring 2027).
pub fn banner_code(term: &DegreePlanTerm) -> String {
    match term.season {
        PlanSeason::Fall => format!("{}10", term.year + 1),
        PlanSeason::Winter => format!("{}20", term.year),
        PlanSeason::Spring => format!("{}30", term.year),
        PlanSeason::SummerA => format!("{}40", term.year),
        PlanSeason::SummerFull => format!("{}50", term.year),
        PlanSeason::SummerB => format!("{}60", term.year),
    }
}

pub fn semester_has_ended(term: &DegreePlanTerm, now: f64) -> bool {
    crate::calendar::approximate_window(&banner_code(term)).is_some_and(|(_, end)| end < now)
}

pub fn next_summary(plan: &DegreePlan, now: f64) -> Option<String> {
    let next = plan
        .terms
        .iter()
        .find(|term| !semester_has_ended(term, now) && !term.courses.is_empty())?;
    Some(format!(
        "{} · {} · {}",
        next.name(),
        credits_phrase(next.credits()),
        courses_phrase(next.courses.len())
    ))
}

pub fn next_line(plan: &DegreePlan, now: f64) -> String {
    if let Some(summary) = next_summary(plan, now) {
        return format!("Next: {summary}");
    }
    if plan.terms.is_empty() {
        return "No semesters planned yet".into();
    }
    if plan.terms.iter().all(|term| semester_has_ended(term, now)) {
        return "No upcoming semesters".into();
    }
    "No courses planned yet".into()
}

pub fn now_unix() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// A schedule opened for one semester of a degree plan.
#[derive(Clone, Debug)]
pub struct SemesterSchedule {
    pub plan: SchedulePlan,
    pub is_new: bool,
    pub course_count: usize,
}

pub fn schedule_for_semester(
    data: &mut UserData,
    semester: &DegreePlanTerm,
    term_code: &str,
) -> Option<SemesterSchedule> {
    let rows: Vec<&DegreePlanCourse> = semester
        .courses
        .iter()
        .filter(|course| course.key.is_some())
        .collect();
    if rows.is_empty() {
        return None;
    }
    let row_ids: HashSet<Uuid> = rows.iter().map(|row| row.id).collect();
    let matching = data.plans.iter().filter(|plan| plan.term_code == term_code);
    let linked = matching.clone().find(|plan| {
        let mut links = plan
            .courses
            .iter()
            .filter_map(|row| row.degree_row_id)
            .peekable();
        links.peek().is_some() && links.all(|id| row_ids.contains(&id))
    });
    if let Some(existing) = linked.or_else(|| {
        matching
            .filter(|plan| plan.courses.iter().all(|row| row.degree_row_id.is_none()))
            .find(|plan| schedule_rows_match(plan, &rows))
    }) {
        let index = data.plans.iter().position(|plan| plan.id == existing.id)?;
        sync_degree_rows(&mut data.plans[index], &rows);
        return Some(SemesterSchedule {
            plan: data.plans[index].clone(),
            is_new: false,
            course_count: rows.len(),
        });
    }
    let names = data
        .plans
        .iter()
        .filter(|plan| plan.term_code == term_code)
        .map(|plan| plan.name.as_str());
    let mut schedule = SchedulePlan {
        id: Uuid::new_v4(),
        name: unique_plan_name(&format!("{} plan", semester.name()), names),
        term_code: term_code.to_string(),
        courses: vec![],
        selected_crns: vec![],
        filters: ScheduleFilters::default(),
        preferences: None,
        favorite_combinations: vec![],
        is_primary: false,
        created_at: 0.0,
        updated_at: 0.0,
    };
    sync_degree_rows(&mut schedule, &rows);
    let id = schedule.id;
    data.add_schedule(schedule);
    let stored = data.plans.iter().find(|plan| plan.id == id).cloned()?;
    Some(SemesterSchedule {
        plan: stored,
        is_new: true,
        course_count: rows.len(),
    })
}

fn schedule_rows_match(plan: &SchedulePlan, rows: &[&DegreePlanCourse]) -> bool {
    if plan.courses.len() != rows.len() {
        return false;
    }
    let mut left: Vec<(CourseKey, Option<String>)> = plan
        .courses
        .iter()
        .map(|course| {
            (
                course.key.clone(),
                chosen_crn(course.pinned_crn.as_deref()).map(str::to_string),
            )
        })
        .collect();
    let mut right: Vec<(CourseKey, Option<String>)> = rows
        .iter()
        .filter_map(|course| {
            course
                .key
                .clone()
                .map(|key| (key, chosen_crn(course.crn.as_deref()).map(str::to_string)))
        })
        .collect();
    left.sort();
    right.sort();
    left == right
}

/// Copies each degree-plan row while preserving schedule pins and row settings.
fn sync_degree_rows(schedule: &mut SchedulePlan, rows: &[&DegreePlanCourse]) {
    let mut used = HashSet::new();
    let mut claimed: HashSet<String> = schedule
        .courses
        .iter()
        .filter_map(|row| chosen_crn(row.pinned_crn.as_deref()).map(str::to_string))
        .collect();
    for course in rows {
        let Some(key) = course.key.as_ref() else {
            continue;
        };
        let pin = chosen_crn(course.crn.as_deref());
        let index = match_schedule_row(schedule, course.id, key, pin, &used).unwrap_or_else(|| {
            let color = schedule.next_color_index();
            schedule.courses.push(PlanCourse {
                id: Uuid::new_v4(),
                key: key.clone(),
                is_required: true,
                excluded_crns: HashSet::new(),
                color_index: color,
                pinned_crn: None,
                degree_row_id: None,
                credits: None,
            });
            schedule.courses.len() - 1
        });
        used.insert(index);
        let row = &mut schedule.courses[index];
        row.degree_row_id = Some(course.id);
        row.credits = Some(course.credits);
        if chosen_crn(row.pinned_crn.as_deref()).is_none() {
            if let Some(pin) = pin.filter(|pin| claimed.insert((*pin).to_string())) {
                row.pinned_crn = Some(pin.to_string());
                if !schedule
                    .selected_crns
                    .iter()
                    .any(|selected| selected == pin)
                {
                    schedule.selected_crns.push(pin.to_string());
                }
            }
        }
    }
}

/// A linked degree row can request a section already held by another schedule row.
pub fn conflicting_degree_pin<'a>(
    schedule: &SchedulePlan,
    row: &PlanCourse,
    plans: &'a [DegreePlan],
) -> Option<&'a str> {
    let id = row.degree_row_id?;
    let degree_row = plans
        .iter()
        .flat_map(|plan| {
            plan.completed
                .iter()
                .chain(plan.terms.iter().flat_map(|term| &term.courses))
        })
        .find(|degree_row| degree_row.id == id)?;
    let pin = chosen_crn(degree_row.crn.as_deref())?;
    (chosen_crn(row.pinned_crn.as_deref()) != Some(pin)
        && schedule.courses.iter().any(|other| {
            other.id != row.id && chosen_crn(other.pinned_crn.as_deref()) == Some(pin)
        }))
    .then_some(pin)
}

fn match_schedule_row(
    schedule: &SchedulePlan,
    degree_row_id: Uuid,
    key: &CourseKey,
    pin: Option<&str>,
    used: &HashSet<usize>,
) -> Option<usize> {
    for (index, row) in schedule.courses.iter().enumerate() {
        if !used.contains(&index) && row.degree_row_id == Some(degree_row_id) {
            return Some(index);
        }
    }
    let mut open = None;
    for (index, row) in schedule.courses.iter().enumerate() {
        if used.contains(&index) || &row.key != key || row.degree_row_id.is_some() {
            continue;
        }
        let existing = chosen_crn(row.pinned_crn.as_deref());
        if pin.is_some() && existing == pin {
            return Some(index);
        }
        if existing.is_none() && open.is_none() {
            open = Some(index);
        }
    }
    open
}

fn match_degree_row(
    draft: &DegreePlan,
    position: usize,
    key: &CourseKey,
    pin: Option<&str>,
    claimed: &HashSet<Uuid>,
) -> Option<Uuid> {
    let planned = &draft.terms[position].courses;
    let available =
        |row: &&DegreePlanCourse| row.key.as_ref() == Some(key) && !claimed.contains(&row.id);
    let exact = planned
        .iter()
        .chain(&draft.completed)
        .filter(available)
        .find(|row| chosen_crn(row.crn.as_deref()) == pin);
    // A pin can fill a planned slot on Linux. Never assign a new section to a completed course.
    exact
        .or_else(|| {
            planned
                .iter()
                .filter(available)
                .find(|row| chosen_crn(row.crn.as_deref()).is_none())
        })
        .map(|row| row.id)
}

fn set_degree_row_credits(plan: &mut DegreePlan, id: Uuid, credits: f64) {
    for row in &mut plan.completed {
        if row.id == id {
            row.credits = credits;
            return;
        }
    }
    for term in &mut plan.terms {
        for row in &mut term.courses {
            if row.id == id {
                row.credits = credits;
                return;
            }
        }
    }
}

/// Which row the user edited. The linked row on the other side gets the same value.
pub enum CreditEdit {
    DegreeRow(Uuid),
    ScheduleRow { plan: Uuid, row_id: Uuid },
}

/// Writes the chosen credits on one row and on the row it is linked to.
/// Rows are never merged.
pub fn set_chosen_credits(data: &mut UserData, edit: CreditEdit, credits: f64) {
    let credits = credits.round();
    match edit {
        CreditEdit::DegreeRow(id) => {
            for plan in &mut data.degree_plans {
                set_degree_row_credits(plan, id, credits);
            }
            for schedule in &mut data.plans {
                for row in &mut schedule.courses {
                    if row.degree_row_id == Some(id) {
                        row.credits = Some(credits);
                    }
                }
            }
        }
        CreditEdit::ScheduleRow { plan, row_id } => {
            let link = {
                let Some(schedule) = data.plans.iter_mut().find(|item| item.id == plan) else {
                    return;
                };
                let Some(row) = schedule.courses.iter_mut().find(|row| row.id == row_id) else {
                    return;
                };
                row.credits = Some(credits);
                row.degree_row_id
            };
            if let Some(id) = link {
                for plan in &mut data.degree_plans {
                    set_degree_row_credits(plan, id, credits);
                }
            }
        }
    }
}

/// Fills a missing variable-credit choice with the default, and clamps a saved
/// choice into a new range. A chosen value is not replaced with the default.
/// Fixed-credit rows are left as they were saved.
pub fn clamp_saved_credits(data: &mut UserData, courses: &[Course]) {
    let find = |key: &CourseKey| courses.iter().find(|course| course.key() == *key);
    for plan in &mut data.degree_plans {
        let rows = plan.completed.iter_mut().chain(
            plan.terms
                .iter_mut()
                .flat_map(|term| term.courses.iter_mut()),
        );
        for row in rows {
            let Some(key) = row.key.clone() else { continue };
            let Some(listed) = find(&key) else { continue };
            if listed.is_variable_credit() {
                row.credits = listed.clamp_credits(row.credits);
            }
        }
    }
    for schedule in &mut data.plans {
        for row in &mut schedule.courses {
            let Some(listed) = find(&row.key) else {
                continue;
            };
            if !listed.is_variable_credit() {
                continue;
            }
            row.credits = Some(match row.credits {
                Some(value) => listed.clamp_credits(value),
                None => listed.default_credits(),
            });
        }
    }
}

/// Pin an open planned row and bring its credits into the section's range.
fn fill_open_crn(
    draft: &mut DegreePlan,
    position: usize,
    id: Uuid,
    pin: &str,
    course: Option<&Course>,
    section: Option<&CourseSection>,
) {
    for row in &mut draft.terms[position].courses {
        if row.id == id && chosen_crn(row.crn.as_deref()).is_none() {
            row.crn = Some(pin.to_string());
            if section.is_some() {
                row.credits = draft_credits(Some(row.credits), course, section);
            }
            return;
        }
    }
}

/// Use the first free numeric suffix, ignoring case and surrounding whitespace.
pub fn unique_plan_name<'a>(base: &str, existing: impl IntoIterator<Item = &'a str>) -> String {
    let taken: HashSet<String> = existing
        .into_iter()
        .map(|name| name.trim().to_lowercase())
        .collect();
    let wanted = base.trim();
    let key = wanted.to_lowercase();
    if !taken.contains(&key) {
        return wanted.to_string();
    }
    let mut number = 2;
    while taken.contains(&format!("{key} {number}")) {
        number += 1;
    }
    format!("{wanted} {number}")
}

pub fn next_semesters(
    plan: &DegreePlan,
    count: usize,
    year: i32,
    month: u32,
) -> Vec<DegreePlanTerm> {
    let order = [
        PlanSeason::Spring,
        PlanSeason::SummerA,
        PlanSeason::SummerB,
        PlanSeason::Fall,
    ];
    let mut year = year;
    let mut season_index = if month < 5 {
        0
    } else if month < 7 {
        1
    } else if month < 9 {
        2
    } else {
        3
    };
    if let Some(last) = plan.terms.last() {
        if let Some(i) = order.iter().position(|s| *s == last.season) {
            year = last.year;
            season_index = i + 1;
        }
    }
    let existing: HashSet<(PlanSeason, i32)> =
        plan.terms.iter().map(|t| (t.season, t.year)).collect();
    let mut result = vec![];
    while result.len() < count {
        if season_index >= order.len() {
            season_index = 0;
            year += 1;
        }
        let candidate = DegreePlanTerm::new(order[season_index], year);
        if !existing.contains(&(candidate.season, candidate.year)) {
            result.push(candidate);
        }
        season_index += 1;
    }
    result
}
