// SPDX-License-Identifier: AGPL-3.0-only
//! Whole-plan course moves across terms that are already on the plan.
//!
//! Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.
//!
//! [`crate::reorder::suggestions`] moves blocking courses out of one semester and can append a
//! semester. This pass does not. It only moves a course into another term the plan already has,
//! using the catalogs handed to it (for the MCP server, the bundled Fall 2026 and Spring 2027
//! snapshots) to confirm sections for each move.

use crate::index::CatalogIndex;
use crate::model::{
    CourseKey, CourseSection, DegreePlan, DegreePlanCourse, PlanSeason, Requisite, ScheduleFilters,
    SchedulePreferences, Term,
};
use crate::offering;
use crate::schedule::{self, Limits, ScheduleCourseInput, ScheduleSort};
use std::collections::BTreeMap;

const MAX_MOVES: usize = 32;
pub const NOTE: &str = "Courses move only among terms already on the plan. A destination needs a confirmed section in its own catalog. Terms without a matching catalog stay unchanged. This whole-plan pass is separate from the one-semester reorder. A pinned course needs its own CRN listed for that course in its term. If the CRN is missing there, or the course has to move, it goes only to a term whose catalog lists the same CRN. Otherwise it stays and is unresolved.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTerm {
    pub season: PlanSeason,
    pub year: i32,
    pub label: String,
    pub code: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotCourse {
    pub subject: String,
    pub number: String,
    pub crn: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanSlot {
    pub term: String,
    pub courses: Vec<SlotCourse>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CourseMove {
    pub subject: String,
    pub number: String,
    pub from: String,
    pub to: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnresolvedCourse {
    pub subject: String,
    pub number: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReorganizeOutcome {
    pub terms: Vec<PlanSlot>,
    pub moves: Vec<CourseMove>,
    pub unresolved: Vec<UnresolvedCourse>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DegreeReorganize {
    pub plan: DegreePlan,
    pub moves: Vec<CourseMove>,
    pub unresolved: Vec<UnresolvedCourse>,
    pub notes: Vec<String>,
}

#[derive(Clone)]
struct WorkTerm {
    label: String,
    sort: i64,
    exact: Option<usize>,
    courses: Vec<SlotCourse>,
}

/// `Fall 2026`, `Spring 2027`, or a six-digit Banner code such as `202710`.
pub fn parse_term_label(raw: &str) -> Option<ParsedTerm> {
    let raw = raw.trim();
    if raw.len() == 6 && raw.chars().all(|c| c.is_ascii_digit()) {
        let term = Term {
            code: raw.to_string(),
            banner_description: String::new(),
        };
        let season = offering::plan_season(term.season());
        let year = term.calendar_year();
        return Some(ParsedTerm {
            season,
            year,
            label: format!("{} {year}", season.export_name()),
            code: Some(raw.to_string()),
        });
    }
    let mut parts: Vec<&str> = raw.split_whitespace().collect();
    let year = parts.pop()?.parse().ok()?;
    let season = PlanSeason::parse_export(&parts.join(" "))?;
    Some(ParsedTerm {
        season,
        year,
        label: format!("{} {year}", season.export_name()),
        code: None,
    })
}

pub fn catalog_for_term(
    catalogs: &[CatalogIndex],
    season: PlanSeason,
    year: i32,
) -> Option<&CatalogIndex> {
    catalogs.iter().find(|index| {
        let term = &index.catalog.term;
        term.calendar_year() == year && season.matches_term_season(term.season())
    })
}

pub fn reorganize(plan: &[PlanSlot], catalogs: &[CatalogIndex]) -> ReorganizeOutcome {
    let mut terms = Vec::new();
    let mut notes = vec![NOTE.to_string()];
    for slot in plan {
        let Some(parsed) = parse_term_label(&slot.term) else {
            notes.push(format!(
                "Left \"{}\" unchanged because the term name was not recognized.",
                slot.term
            ));
            terms.push(WorkTerm {
                label: slot.term.clone(),
                sort: i64::MAX,
                exact: None,
                courses: slot.courses.clone(),
            });
            continue;
        };
        // A Banner code identifies one specific snapshot, even when another
        // college has a catalog for the same season and year.
        let exact = catalogs.iter().position(|index| {
            let term = &index.catalog.term;
            match &parsed.code {
                Some(code) => term.code == *code,
                None => {
                    term.calendar_year() == parsed.year
                        && offering::plan_season(term.season()) == parsed.season
                }
            }
        });
        terms.push(WorkTerm {
            label: slot.term.clone(),
            // Winter precedes spring and Summer A precedes full summer even
            // though each pair shares a start month.
            sort: (i64::from(parsed.year) * 12 + i64::from(parsed.season.start_month())) * 4
                + i64::from(parsed.season.order_within_month()),
            exact,
            courses: slot.courses.clone(),
        });
    }

    let mut moves = Vec::new();
    let mut unresolved = Vec::new();
    move_unoffered(
        &mut terms,
        catalogs,
        &mut moves,
        &mut unresolved,
        &mut notes,
    );
    move_clashes(
        &mut terms,
        catalogs,
        &mut moves,
        &mut unresolved,
        &mut notes,
    );

    ReorganizeOutcome {
        terms: terms
            .into_iter()
            .map(|term| PlanSlot {
                term: term.label,
                courses: term.courses,
            })
            .collect(),
        moves,
        unresolved,
        notes,
    }
}

pub fn reorganize_degree_plan(plan: &DegreePlan, catalogs: &[CatalogIndex]) -> DegreeReorganize {
    let slots: Vec<PlanSlot> = plan
        .terms
        .iter()
        .map(|term| PlanSlot {
            term: term.name(),
            courses: term
                .courses
                .iter()
                .filter_map(|course| {
                    let key = course.key.clone()?;
                    Some(SlotCourse {
                        subject: key.subject,
                        number: key.number,
                        crn: course.crn.clone(),
                    })
                })
                .collect(),
        })
        .collect();
    let outcome = reorganize(&slots, catalogs);
    if outcome.moves.is_empty() {
        return DegreeReorganize {
            plan: plan.clone(),
            moves: Vec::new(),
            unresolved: outcome.unresolved,
            notes: outcome.notes,
        };
    }
    // Keep untouched terms intact, including custom rows and repeated course IDs.
    let changed: Vec<_> = outcome
        .terms
        .iter()
        .enumerate()
        .filter(|(index, slot)| **slot != slots[*index])
        .collect();
    let mut pool: Vec<DegreePlanCourse> = changed
        .iter()
        .flat_map(|(index, _)| {
            plan.terms[*index]
                .courses
                .iter()
                .filter(|course| course.key.is_some())
        })
        .cloned()
        .collect();
    let mut next = plan.clone();
    for (index, slot) in changed {
        let mut rebuilt: Vec<DegreePlanCourse> = plan.terms[index]
            .courses
            .iter()
            .filter(|course| course.key.is_none())
            .cloned()
            .collect();
        for slot_course in &slot.courses {
            if let Some(course) = take_matching_course(&mut pool, slot_course) {
                rebuilt.push(course);
            }
        }
        next.terms[index].courses = rebuilt;
    }
    DegreeReorganize {
        plan: next,
        moves: outcome.moves,
        unresolved: outcome.unresolved,
        notes: outcome.notes,
    }
}

fn course_key(course: &SlotCourse) -> CourseKey {
    CourseKey {
        subject: course.subject.trim().to_ascii_uppercase(),
        number: course.number.trim().to_string(),
    }
}

/// Pull the degree-plan row for this slot without giving it another row's CRN.
fn take_matching_course(
    pool: &mut Vec<DegreePlanCourse>,
    slot: &SlotCourse,
) -> Option<DegreePlanCourse> {
    let same_key = |course: &DegreePlanCourse| {
        course.key.as_ref().is_some_and(|key| {
            key.subject.eq_ignore_ascii_case(&slot.subject)
                && key.number.eq_ignore_ascii_case(&slot.number)
        })
    };
    let pinned = crate::planlogic::chosen_crn(slot.crn.as_deref());
    let position = if let Some(crn) = pinned {
        pool.iter()
            .position(|course| same_key(course) && course.crn.as_deref() == Some(crn))
    } else {
        pool.iter().position(|course| {
            same_key(course) && crate::planlogic::chosen_crn(course.crn.as_deref()).is_none()
        })
    };
    let position = position.or_else(|| pool.iter().position(same_key))?;
    Some(pool.remove(position))
}

fn move_unoffered(
    terms: &mut [WorkTerm],
    catalogs: &[CatalogIndex],
    moves: &mut Vec<CourseMove>,
    unresolved: &mut Vec<UnresolvedCourse>,
    notes: &mut Vec<String>,
) {
    for index in 0..terms.len() {
        // Missing evidence is not a reason to move a course out of a term.
        let Some(source) = terms[index].exact.map(|i| &catalogs[i]) else {
            continue;
        };
        let mut course_index = 0;
        while course_index < terms[index].courses.len() && moves.len() < MAX_MOVES {
            let key = course_key(&terms[index].courses[course_index]);
            let crn =
                crate::planlogic::chosen_crn(terms[index].courses[course_index].crn.as_deref());
            if offers(source, &key, crn) {
                course_index += 1;
                continue;
            }
            let reason = match crn {
                Some(crn) => format!("{} does not list CRN {crn} for {key}.", terms[index].label),
                None => format!("{key} has no sections in {}.", terms[index].label),
            };
            if let Err(blocked) = relocate(terms, catalogs, index, course_index, &reason, moves) {
                unresolved.push(UnresolvedCourse {
                    subject: key.subject,
                    number: key.number,
                    reason: blocked.clone(),
                });
                notes.push(blocked);
                course_index += 1;
                continue;
            }
        }
    }
}

fn move_clashes(
    terms: &mut [WorkTerm],
    catalogs: &[CatalogIndex],
    moves: &mut Vec<CourseMove>,
    unresolved: &mut Vec<UnresolvedCourse>,
    notes: &mut Vec<String>,
) {
    for _ in 0..MAX_MOVES {
        if moves.len() >= MAX_MOVES {
            break;
        }
        if let Some((term_index, course_index, reason)) = first_crn_clash(terms, catalogs) {
            if let Err(blocked) =
                relocate(terms, catalogs, term_index, course_index, &reason, moves)
            {
                let key = course_key(&terms[term_index].courses[course_index]);
                unresolved.push(UnresolvedCourse {
                    subject: key.subject,
                    number: key.number,
                    reason: blocked.clone(),
                });
                notes.push(blocked);
                break;
            }
            continue;
        }
        if let Some((term_index, course_index, reason)) = first_generated_clash(terms, catalogs) {
            if let Err(blocked) =
                relocate(terms, catalogs, term_index, course_index, &reason, moves)
            {
                let key = course_key(&terms[term_index].courses[course_index]);
                unresolved.push(UnresolvedCourse {
                    subject: key.subject,
                    number: key.number,
                    reason: blocked.clone(),
                });
                notes.push(blocked);
                break;
            }
            continue;
        }
        break;
    }
}

fn first_crn_clash(
    terms: &[WorkTerm],
    catalogs: &[CatalogIndex],
) -> Option<(usize, usize, String)> {
    for (term_index, term) in terms.iter().enumerate() {
        let Some(catalog) = term.exact.map(|index| &catalogs[index]) else {
            continue;
        };
        for left in 0..term.courses.len() {
            for right in (left + 1)..term.courses.len() {
                if sections_conflict(catalog, &term.courses[left], &term.courses[right]) {
                    let course = &term.courses[right];
                    return Some((
                        term_index,
                        right,
                        format!(
                            "{} {} overlaps {} {} in {}.",
                            course.subject,
                            course.number,
                            term.courses[left].subject,
                            term.courses[left].number,
                            term.label
                        ),
                    ));
                }
            }
        }
    }
    None
}

/// The section with this CRN, only if it belongs to this course.
fn pinned_section<'a>(
    catalog: &'a CatalogIndex,
    key: &CourseKey,
    crn: &str,
) -> Option<&'a CourseSection> {
    catalog
        .section_crn(crn)
        .filter(|section| section.course_key() == *key)
}

/// A chosen CRN must be one of the course's own sections. Without one, any
/// section of the course will do.
fn offers(catalog: &CatalogIndex, key: &CourseKey, crn: Option<&str>) -> bool {
    match crn {
        Some(crn) => pinned_section(catalog, key, crn).is_some(),
        None => !catalog.sections_for(key).is_empty(),
    }
}

fn sections_conflict(catalog: &CatalogIndex, left: &SlotCourse, right: &SlotCourse) -> bool {
    let section = |course: &SlotCourse| {
        let crn = crate::planlogic::chosen_crn(course.crn.as_deref())?;
        pinned_section(catalog, &course_key(course), crn)
    };
    match (section(left), section(right)) {
        (Some(left), Some(right)) => left.conflicts_with(right),
        _ => false,
    }
}

fn first_generated_clash(
    terms: &[WorkTerm],
    catalogs: &[CatalogIndex],
) -> Option<(usize, usize, String)> {
    for (term_index, term) in terms.iter().enumerate() {
        if term.courses.len() < 2 || term.courses.len() > 6 {
            continue;
        }
        if term.courses.iter().any(|course| course.crn.is_some()) {
            continue;
        }
        let Some(catalog) = term.exact.map(|index| &catalogs[index]) else {
            continue;
        };
        let inputs: Vec<ScheduleCourseInput> = term
            .courses
            .iter()
            .map(|course| {
                let key = course_key(course);
                ScheduleCourseInput::new(key.clone(), true, catalog.sections_for(&key))
            })
            .filter(|input| !input.sections.is_empty())
            .collect();
        if inputs.len() != term.courses.len() {
            continue;
        }
        let generated = schedule::generate(
            &inputs,
            &ScheduleFilters::default(),
            &SchedulePreferences::default(),
            ScheduleSort::Best,
            &Limits::blocker_probe(),
        );
        if !generated.schedules.is_empty() {
            continue;
        }
        let Some(pair) = generated.diagnostics.conflicting_pairs.first() else {
            continue;
        };
        let position = term
            .courses
            .iter()
            .position(|course| course_key(course) == pair.second)
            .or_else(|| {
                term.courses
                    .iter()
                    .position(|course| course_key(course) == pair.first)
            });
        let Some(position) = position else {
            continue;
        };
        let course = &term.courses[position];
        return Some((
            term_index,
            position,
            format!(
                "{} {} clashes with another course in {}.",
                course.subject, course.number, term.label
            ),
        ));
    }
    None
}

fn relocate(
    terms: &mut [WorkTerm],
    catalogs: &[CatalogIndex],
    from: usize,
    course_index: usize,
    reason: &str,
    moves: &mut Vec<CourseMove>,
) -> Result<(), String> {
    if moves.len() >= MAX_MOVES || course_index >= terms[from].courses.len() {
        return Err("No further courses can move.".into());
    }
    let course = terms[from].courses[course_index].clone();
    let key = course_key(&course);
    let incoming = course.crn.as_deref();
    let dest = destination(terms, catalogs, from, &key, incoming)?;
    terms[from].courses.remove(course_index);
    terms[dest].courses.push(course);
    moves.push(CourseMove {
        subject: key.subject,
        number: key.number,
        from: terms[from].label.clone(),
        to: terms[dest].label.clone(),
        reason: reason.to_string(),
    });
    Ok(())
}

fn destination(
    terms: &[WorkTerm],
    catalogs: &[CatalogIndex],
    from: usize,
    key: &CourseKey,
    incoming: Option<&str>,
) -> Result<usize, String> {
    let origin = terms[from].sort;
    let pinned = crate::planlogic::chosen_crn(incoming);
    let mut candidates: Vec<usize> = (0..terms.len())
        .filter(|&index| {
            index != from
                && terms[index]
                    .exact
                    .is_some_and(|i| offers(&catalogs[i], key, pinned))
        })
        .collect();
    candidates.sort_by_key(|index| {
        let target = terms[*index].sort;
        (target <= origin, target.abs_diff(origin))
    });
    let mut blocked: Option<String> = None;
    for index in candidates {
        let existing: Vec<Option<&str>> = terms[index]
            .courses
            .iter()
            .filter(|course| course_key(course) == *key)
            .map(|course| course.crn.as_deref())
            .collect();
        if !crate::planlogic::repeated_course_allowed(existing, incoming) {
            continue;
        }
        if let Some(reason) = prerequisite_block(terms, catalogs, from, index, key, incoming) {
            if blocked.is_none() {
                blocked = Some(reason);
            }
            continue;
        }
        return Ok(index);
    }
    Err(blocked.unwrap_or_else(|| {
        let label = &terms[from].label;
        let Some(crn) = pinned else {
            return format!(
                "{key} stays in {label} because no other eligible term on the plan has a confirmed section."
            );
        };
        let stays = format!(
            "{key} stays pinned to CRN {crn} in {label} because no other eligible term on the plan lists that section."
        );
        let listed = terms[from]
            .exact
            .is_some_and(|i| offers(&catalogs[i], key, pinned));
        if listed {
            stays
        } else {
            format!("{label} does not list CRN {crn} for {key}. {stays}")
        }
    }))
}

/// Prerequisite order is kept only among courses on the plan. A prerequisite
/// that is not on the plan (completed, transferred, or AP) does not block a
/// move. A planned prerequisite must stay in a strictly earlier term, and a
/// later planned course that requires the moved course must stay later.
/// Corequisites are not part of this check.
fn prerequisite_block(
    terms: &[WorkTerm],
    catalogs: &[CatalogIndex],
    from: usize,
    dest: usize,
    key: &CourseKey,
    incoming: Option<&str>,
) -> Option<String> {
    let simulated = simulate_move(terms, from, dest, key, incoming);
    let (prerequisite, dependent) = order_conflict(&simulated, catalogs, key, terms[dest].sort)?;
    Some(format!(
        "Moving {key} to {} would break prerequisite order. {} must precede {dependent}.",
        terms[dest].label,
        prerequisite.summary()
    ))
}

fn simulate_move(
    terms: &[WorkTerm],
    from: usize,
    dest: usize,
    key: &CourseKey,
    incoming: Option<&str>,
) -> Vec<WorkTerm> {
    let mut terms = terms.to_vec();
    let Some(position) = terms[from].courses.iter().position(|course| {
        course_key(course) == *key
            && crate::planlogic::chosen_crn(course.crn.as_deref())
                == crate::planlogic::chosen_crn(incoming)
    }) else {
        return terms;
    };
    let course = terms[from].courses.remove(position);
    terms[dest].courses.push(course);
    terms
}

fn order_conflict(
    terms: &[WorkTerm],
    catalogs: &[CatalogIndex],
    moved: &CourseKey,
    destination: i64,
) -> Option<(Requisite, CourseKey)> {
    let placed = placement(terms);
    // This row must qualify at its own destination, even if a different
    // section of the same number is pinned to another semester.
    if let Some(Some(requisite)) = known_prereq(catalogs, moved) {
        if let Some(late) = late_prerequisite(requisite, destination, &placed) {
            return Some((late, moved.clone()));
        }
    }
    for (other, sort) in &placed {
        if other == moved {
            continue;
        }
        let Some(Some(requisite)) = known_prereq(catalogs, other) else {
            continue;
        };
        if requisite.any_course(&|key| key == moved) {
            if let Some(late) = late_prerequisite(requisite, *sort, &placed) {
                return Some((late, other.clone()));
            }
        }
    }
    None
}

/// The earliest occurrence can satisfy a later course. Checking each
/// dependent at its earliest occurrence also protects all its later rows.
fn placement(terms: &[WorkTerm]) -> BTreeMap<CourseKey, i64> {
    let mut placed = BTreeMap::new();
    for term in terms {
        for course in &term.courses {
            let first = placed.entry(course_key(course)).or_insert(term.sort);
            *first = (*first).min(term.sort);
        }
    }
    placed
}

/// Report one blocking requirement. For alternatives every branch must
/// fail, so keep the choices together instead of naming one as mandatory.
fn late_prerequisite(
    requisite: &Requisite,
    course_sort: i64,
    placed: &BTreeMap<CourseKey, i64>,
) -> Option<Requisite> {
    match requisite {
        Requisite::Course(key) => placed
            .get(key)
            .filter(|&&sort| sort >= course_sort)
            .map(|_| requisite.clone()),
        Requisite::Test { .. } => None,
        Requisite::And(items) => items
            .iter()
            .find_map(|item| late_prerequisite(item, course_sort, placed)),
        Requisite::Or(items) => {
            let late = items
                .iter()
                .map(|item| late_prerequisite(item, course_sort, placed))
                .collect::<Option<Vec<_>>>()?;
            (!late.is_empty()).then_some(Requisite::Or(late))
        }
    }
}

fn known_prereq<'a>(
    catalogs: &'a [CatalogIndex],
    key: &CourseKey,
) -> Option<Option<&'a Requisite>> {
    for index in catalogs {
        if let Some(course) = index.course(key) {
            if course.details_loaded {
                return Some(course.prereqs.as_ref());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TermCatalog;
    use serde_json::json;

    fn catalog(
        code: &str,
        description: &str,
        rows: &[(&str, &str, &str, i32, i32)],
    ) -> CatalogIndex {
        let courses: Vec<_> = rows
            .iter()
            .map(|(subject, number, _, _, _)| {
                json!({
                    "subject": subject,
                    "number": number,
                    "title": format!("{subject} {number}"),
                    "minCredits": 4,
                    "maxCredits": 4
                })
            })
            .collect();
        let sections: Vec<_> = rows
            .iter()
            .map(|(subject, number, crn, start, end)| {
                json!({
                    "crn": crn,
                    "subject": subject,
                    "number": number,
                    "meetings": [{ "days": 2, "start": start, "end": end }]
                })
            })
            .collect();
        let value = json!({
            "version": 1,
            "term": { "code": code, "bannerDescription": description },
            "courses": courses,
            "sections": sections,
            "subjects": [],
            "attributes": [],
            "campuses": []
        });
        let catalog: TermCatalog = serde_json::from_value(value).unwrap();
        CatalogIndex::build(catalog)
    }

    #[test]
    fn moves_an_unoffered_course_into_an_existing_later_term() {
        let fall = catalog(
            "202710",
            "Fall 2026 Semester",
            &[("CS", "2500", "10001", 540, 600)],
        );
        let spring = catalog(
            "202730",
            "Spring 2027 Semester",
            &[
                ("CS", "2500", "20001", 540, 600),
                ("CS", "2510", "20002", 660, 720),
            ],
        );
        let outcome = reorganize(
            &[
                PlanSlot {
                    term: "Fall 2026".into(),
                    courses: vec![SlotCourse {
                        subject: "CS".into(),
                        number: "2510".into(),
                        crn: None,
                    }],
                },
                PlanSlot {
                    term: "Spring 2027".into(),
                    courses: vec![],
                },
            ],
            &[fall, spring],
        );
        assert_eq!(outcome.terms.len(), 2, "the pass does not add a semester");
        assert!(outcome.terms[0].courses.is_empty());
        assert_eq!(outcome.terms[1].courses[0].number, "2510");
        assert_eq!(outcome.moves.len(), 1);
        assert_eq!(outcome.moves[0].from, "Fall 2026");
        assert_eq!(outcome.moves[0].to, "Spring 2027");
    }

    #[test]
    fn undated_terms_and_seasonal_estimates_cannot_supply_or_receive_courses() {
        let fall = catalog("202710", "Fall 2026", &[]);
        let spring = catalog_requiring(
            "202730",
            "Spring 2027",
            &[("CS", "2510", "1", 540, 600, None)],
        );
        let catalogs = [fall, spring];
        let course = SlotCourse {
            subject: "CS".into(),
            number: "2510".into(),
            crn: None,
        };
        for label in ["TBD", "Winter 2027", "Spring 2028"] {
            let plan = [
                PlanSlot {
                    term: "Fall 2026".into(),
                    courses: vec![course.clone()],
                },
                PlanSlot {
                    term: label.into(),
                    courses: vec![],
                },
            ];
            let outcome = reorganize(&plan, &catalogs);
            assert_eq!(outcome.terms, plan);
            assert!(outcome.moves.is_empty());
            assert_eq!(outcome.unresolved.len(), 1);
            assert_eq!(outcome.unresolved[0].number, "2510");
        }

        // No Fall 2026 sections does not prove the course is absent in Fall 2027.
        for label in ["TBD", "Fall 2027"] {
            let plan = [
                PlanSlot {
                    term: label.into(),
                    courses: vec![course.clone()],
                },
                PlanSlot {
                    term: "Spring 2027".into(),
                    courses: vec![],
                },
            ];
            let outcome = reorganize(&plan, &catalogs);
            assert_eq!(outcome.terms, plan);
            assert!(outcome.moves.is_empty());
            assert!(outcome.unresolved.is_empty());
        }
    }

    #[test]
    fn leaves_the_course_when_the_plan_has_no_term_that_offers_it() {
        let fall = catalog(
            "202710",
            "Fall 2026 Semester",
            &[("CS", "2500", "10001", 540, 600)],
        );
        let spring = catalog(
            "202730",
            "Spring 2027 Semester",
            &[("CS", "2510", "20002", 660, 720)],
        );
        let outcome = reorganize(
            &[PlanSlot {
                term: "Fall 2026".into(),
                courses: vec![SlotCourse {
                    subject: "CS".into(),
                    number: "2510".into(),
                    crn: None,
                }],
            }],
            &[fall, spring],
        );
        assert_eq!(outcome.terms.len(), 1);
        assert!(outcome.moves.is_empty());
        assert_eq!(outcome.terms[0].courses[0].number, "2510");
    }

    #[test]
    fn moves_a_clashing_section_into_the_other_term() {
        let rows = &[
            ("CS", "2500", "10001", 540, 600),
            ("CS", "2510", "10002", 570, 630),
        ];
        let fall = catalog("202710", "Fall 2026 Semester", rows);
        let spring = catalog(
            "202730",
            "Spring 2027 Semester",
            &[
                ("CS", "2500", "20001", 540, 600),
                ("CS", "2510", "20002", 540, 600),
            ],
        );
        let outcome = reorganize(
            &[
                PlanSlot {
                    term: "202710".into(),
                    courses: vec![
                        SlotCourse {
                            subject: "CS".into(),
                            number: "2500".into(),
                            crn: Some("10001".into()),
                        },
                        SlotCourse {
                            subject: "CS".into(),
                            number: "2510".into(),
                            crn: Some("10002".into()),
                        },
                    ],
                },
                PlanSlot {
                    term: "202730".into(),
                    courses: vec![],
                },
            ],
            &[fall, spring],
        );
        assert!(outcome.moves.is_empty());
        assert_eq!(outcome.terms[0].courses.len(), 2);
        assert!(outcome.terms[1].courses.is_empty());
        assert_eq!(outcome.terms[0].courses[0].crn.as_deref(), Some("10001"));
        assert_eq!(outcome.terms[0].courses[1].crn.as_deref(), Some("10002"));
        assert_eq!(outcome.unresolved.len(), 1);
        assert_eq!(outcome.unresolved[0].number, "2510");
        assert!(outcome.unresolved[0].reason.contains("pinned to CRN 10002"));
    }

    #[test]
    fn moves_an_unpinned_clash_into_the_other_term() {
        let rows = &[
            ("CS", "2500", "10001", 540, 600),
            ("CS", "2510", "10002", 570, 630),
        ];
        let fall = catalog("202710", "Fall 2026 Semester", rows);
        let spring = catalog(
            "202730",
            "Spring 2027 Semester",
            &[
                ("CS", "2500", "20001", 540, 600),
                ("CS", "2510", "20002", 540, 600),
            ],
        );
        let outcome = reorganize(
            &[
                PlanSlot {
                    term: "202710".into(),
                    courses: vec![
                        SlotCourse {
                            subject: "CS".into(),
                            number: "2500".into(),
                            crn: None,
                        },
                        SlotCourse {
                            subject: "CS".into(),
                            number: "2510".into(),
                            crn: None,
                        },
                    ],
                },
                PlanSlot {
                    term: "202730".into(),
                    courses: vec![],
                },
            ],
            &[fall, spring],
        );
        assert_eq!(outcome.terms[0].courses.len(), 1);
        assert_eq!(outcome.terms[1].courses.len(), 1);
        assert!(outcome.terms[1].courses[0].crn.is_none());
        assert_eq!(outcome.moves.len(), 1);
        assert_eq!(outcome.moves[0].to, "202730");
    }

    #[test]
    fn distinct_topic_crns_stay_on_their_own_rows() {
        let fall = catalog(
            "202710",
            "Fall 2026 Semester",
            &[
                ("CS", "5976", "44444", 540, 600),
                ("CS", "5976", "55555", 780, 840),
            ],
        );
        let spring = catalog(
            "202730",
            "Spring 2027 Semester",
            &[("CS", "2510", "20002", 660, 720)],
        );
        let mut networks = DegreePlanCourse::catalog(
            CourseKey {
                subject: "CS".into(),
                number: "5976".into(),
            },
            "Networks",
            4.0,
        );
        networks.crn = Some("44444".into());
        let mut graphics = DegreePlanCourse::catalog(
            CourseKey {
                subject: "CS".into(),
                number: "5976".into(),
            },
            "Graphics",
            4.0,
        );
        graphics.crn = Some("55555".into());
        let fundamentals = DegreePlanCourse::catalog(
            CourseKey {
                subject: "CS".into(),
                number: "2510".into(),
            },
            "Fundamentals 2",
            4.0,
        );
        let mut plan = DegreePlan {
            terms: vec![
                crate::model::DegreePlanTerm {
                    courses: vec![networks, graphics, fundamentals],
                    ..crate::model::DegreePlanTerm::new(PlanSeason::Fall, 2026)
                },
                crate::model::DegreePlanTerm::new(PlanSeason::Spring, 2027),
            ],
            ..DegreePlan::default()
        };
        plan.sort_terms();
        let result = reorganize_degree_plan(&plan, &[fall, spring]);
        assert_eq!(result.moves.len(), 1);
        assert_eq!(result.moves[0].number, "2510");
        let fall = result
            .plan
            .terms
            .iter()
            .find(|term| term.season == PlanSeason::Fall)
            .unwrap();
        assert_eq!(fall.courses.len(), 2);
        assert_eq!(fall.courses[0].title, "Networks");
        assert_eq!(fall.courses[0].crn.as_deref(), Some("44444"));
        assert_eq!(fall.courses[1].title, "Graphics");
        assert_eq!(fall.courses[1].crn.as_deref(), Some("55555"));
    }

    #[test]
    fn degree_plan_keeps_course_identity_when_it_moves() {
        let fall = catalog(
            "202710",
            "Fall 2026 Semester",
            &[("CS", "2500", "10001", 540, 600)],
        );
        let spring = catalog(
            "202730",
            "Spring 2027 Semester",
            &[
                ("CS", "2500", "20001", 540, 600),
                ("CS", "2510", "20002", 660, 720),
            ],
        );
        let course = DegreePlanCourse::catalog(
            CourseKey {
                subject: "CS".into(),
                number: "2510".into(),
            },
            "Fundamentals 2",
            4.0,
        );
        let id = course.id;
        let unverified = crate::model::DegreePlanTerm {
            courses: vec![
                DegreePlanCourse::catalog(course.key.clone().unwrap(), "Repeat", 4.0),
                DegreePlanCourse::other("Elective", "", 4.0),
            ],
            ..crate::model::DegreePlanTerm::new(PlanSeason::Fall, 2025)
        };
        let mut plan = DegreePlan {
            terms: vec![
                unverified.clone(),
                crate::model::DegreePlanTerm {
                    courses: vec![course],
                    ..crate::model::DegreePlanTerm::new(PlanSeason::Fall, 2026)
                },
                crate::model::DegreePlanTerm::new(PlanSeason::Spring, 2027),
            ],
            ..DegreePlan::default()
        };
        plan.sort_terms();
        let result = reorganize_degree_plan(&plan, &[fall, spring]);
        assert_eq!(result.plan.terms[0], unverified);
        assert_eq!(result.moves.len(), 1);
        let spring = result
            .plan
            .terms
            .iter()
            .find(|term| term.season == PlanSeason::Spring)
            .unwrap();
        assert_eq!(spring.courses[0].id, id);
        assert_eq!(spring.courses[0].title, "Fundamentals 2");
    }

    fn catalog_requiring(
        code: &str,
        description: &str,
        rows: &[(&str, &str, &str, i32, i32, Option<(&str, &str)>)],
    ) -> CatalogIndex {
        let courses: Vec<_> = rows
            .iter()
            .map(|(subject, number, _, _, _, prereq)| {
                let mut course = json!({
                    "subject": subject,
                    "number": number,
                    "title": format!("{subject} {number}"),
                    "minCredits": 4,
                    "maxCredits": 4,
                    "detailsLoaded": true
                });
                if let Some((ps, pn)) = prereq {
                    course["prereqs"] = json!({ "s": ps, "n": pn });
                }
                course
            })
            .collect();
        let sections: Vec<_> = rows
            .iter()
            .map(|(subject, number, crn, start, end, _)| {
                json!({
                    "crn": crn,
                    "subject": subject,
                    "number": number,
                    "meetings": [{ "days": 2, "start": start, "end": end }]
                })
            })
            .collect();
        let value = json!({
            "version": 1,
            "term": { "code": code, "bannerDescription": description },
            "courses": courses,
            "sections": sections,
            "subjects": [],
            "attributes": [],
            "campuses": []
        });
        CatalogIndex::build(serde_json::from_value::<TermCatalog>(value).unwrap())
    }

    fn pinned(term: &str, courses: &[(&str, &str)]) -> PlanSlot {
        PlanSlot {
            term: term.into(),
            courses: courses
                .iter()
                .map(|(number, crn)| SlotCourse {
                    subject: "CS".into(),
                    number: (*number).into(),
                    crn: Some((*crn).into()),
                })
                .collect(),
        }
    }

    /// Fall offers CS 2510 as 10002. Spring offers it as 20002.
    fn pinned_catalogs() -> [CatalogIndex; 2] {
        [
            catalog(
                "202710",
                "Fall 2026",
                &[
                    ("CS", "2500", "10001", 540, 600),
                    ("CS", "2510", "10002", 570, 630),
                ],
            ),
            catalog(
                "202730",
                "Spring 2027",
                &[
                    ("CS", "2500", "20001", 540, 600),
                    ("CS", "2510", "20002", 540, 600),
                ],
            ),
        ]
    }

    #[test]
    fn a_pin_from_another_term_moves_even_when_the_source_has_other_sections() {
        let result = reorganize(
            &[
                pinned("Fall 2026", &[("2510", " 20002 ")]),
                pinned("Spring 2027", &[]),
            ],
            &pinned_catalogs(),
        );
        assert!(result.unresolved.is_empty());
        assert!(result.terms[0].courses.is_empty());
        assert_eq!(result.terms[1].courses[0].crn.as_deref(), Some(" 20002 "));
        assert_eq!(result.moves.len(), 1);
        assert_eq!(result.moves[0].to, "Spring 2027");
        assert_eq!(
            result.moves[0].reason,
            "Fall 2026 does not list CRN 20002 for CS 2510."
        );
    }

    #[test]
    fn a_pin_missing_from_every_snapshot_is_unresolved() {
        // 10001 exists, but it belongs to CS 2500. It must not count for
        // CS 2510 or be reported as a clash with the CS 2500 row.
        for crn in ["99999", "10001"] {
            let plan = [
                pinned("Fall 2026", &[("2500", "10001"), ("2510", crn)]),
                pinned("Spring 2027", &[]),
            ];
            let result = reorganize(&plan, &pinned_catalogs());
            assert_eq!(result.terms, plan);
            assert!(result.moves.is_empty());
            assert_eq!(result.unresolved.len(), 1, "{crn}");
            assert_eq!(result.unresolved[0].number, "2510");
            assert_eq!(
                result.unresolved[0].reason,
                format!("Fall 2026 does not list CRN {crn} for CS 2510. CS 2510 stays pinned to CRN {crn} in Fall 2026 because no other eligible term on the plan lists that section.")
            );
        }
    }

    #[test]
    fn a_pin_stays_in_a_listed_term_or_one_without_a_snapshot() {
        for (term, crn) in [
            ("Fall 2026", "10002"),
            ("TBD", "20002"),
            ("Fall 2027", "20002"),
        ] {
            let plan = [pinned(term, &[("2510", crn)]), pinned("Spring 2027", &[])];
            let result = reorganize(&plan, &pinned_catalogs());
            assert_eq!(result.terms, plan);
            assert!(result.moves.is_empty());
            assert!(result.unresolved.is_empty());
        }
    }

    #[test]
    fn a_winter_prerequisite_counts_even_when_the_spring_repeat_is_listed_first() {
        let winter = catalog("202720", "Winter 2027", &[("CS", "3500", "1", 540, 600)]);
        let spring = catalog_requiring(
            "202730",
            "Spring 2027",
            &[
                ("CS", "3500", "2", 540, 600, None),
                ("CS", "4500", "3", 660, 720, Some(("CS", "3500"))),
            ],
        );
        let result = reorganize(
            &[
                pinned("202730", &[("3500", "2")]),
                pinned("202720", &[("3500", "1"), ("4500", "3")]),
            ],
            &[winter, spring],
        );
        assert!(result.unresolved.is_empty());
        assert_eq!(result.moves.len(), 1);
        assert_eq!(result.moves[0].to, "202730");
    }

    #[test]
    fn a_later_repeat_cannot_hide_a_dependent_in_the_proposed_semester() {
        let fall = catalog("202710", "Fall 2026", &[]);
        let spring = catalog_requiring(
            "202730",
            "Spring 2027",
            &[
                ("CS", "3500", "1", 540, 600, None),
                ("CS", "4500", "2", 660, 720, Some(("CS", "3500"))),
            ],
        );
        let later = catalog("202810", "Fall 2027", &[("CS", "4500", "3", 540, 600)]);
        let plan = [
            pinned("202810", &[("4500", "3")]),
            pinned("202730", &[("4500", "2")]),
            pinned("202710", &[("3500", "1")]),
        ];
        let result = reorganize(&plan, &[fall, spring, later]);
        assert!(result.moves.is_empty());
        assert_eq!(result.terms, plan);
        assert_eq!(result.unresolved.len(), 1);
        assert_eq!(
            result.unresolved[0].reason,
            "Moving CS 3500 to 202730 would break prerequisite order. CS 3500 must precede CS 4500."
        );
    }

    #[test]
    fn the_moved_row_qualifies_at_its_destination_independently_of_another_pin() {
        let fall = catalog_requiring(
            "202710",
            "Fall 2026",
            &[("CS", "4500", "1", 540, 600, Some(("CS", "3500")))],
        );
        let spring = catalog("202730", "Spring 2027", &[("CS", "3500", "2", 540, 600)]);
        let later = catalog("202810", "Fall 2027", &[("CS", "4500", "3", 540, 600)]);
        let result = reorganize(
            &[
                pinned("202710", &[("4500", "1")]),
                pinned("202730", &[("3500", "2"), ("4500", "3")]),
                pinned("202810", &[]),
            ],
            &[fall, spring, later],
        );
        assert_eq!(result.moves.len(), 1);
        assert_eq!(result.moves[0].to, "202810");
        assert_eq!(result.terms[2].courses[0].crn.as_deref(), Some("3"));
    }

    #[test]
    fn mcp_reorganization_checks_planned_prerequisites_only() {
        let mut fall = catalog("202710", "Fall 2026", &[("CS", "4500", "1", 540, 600)]).catalog;
        fall.courses[0].coreqs = Some(Requisite::Course(CourseKey::parse("CS 4501").unwrap()));
        let spring = catalog("202730", "Spring 2027", &[("CS", "4501", "2", 540, 600)]);
        let result = reorganize(
            &[
                pinned("202710", &[]),
                pinned("202730", &[("4500", "1"), ("4501", "2")]),
            ],
            &[CatalogIndex::build(fall), spring],
        );
        assert_eq!(result.moves.len(), 1);
        assert_eq!(result.moves[0].to, "202710");
    }

    #[test]
    fn an_off_plan_prerequisite_does_not_block_the_move() {
        let fall = catalog_requiring("202710", "Fall 2026 Semester", &[]);
        let spring = catalog_requiring(
            "202730",
            "Spring 2027 Semester",
            &[("CS", "4500", "20001", 540, 600, Some(("CS", "3500")))],
        );
        let outcome = reorganize(
            &[
                PlanSlot {
                    term: "202710".into(),
                    courses: vec![SlotCourse {
                        subject: "CS".into(),
                        number: "4500".into(),
                        crn: None,
                    }],
                },
                PlanSlot {
                    term: "202730".into(),
                    courses: vec![],
                },
            ],
            &[fall, spring],
        );
        assert!(outcome.unresolved.is_empty());
        assert_eq!(outcome.moves.len(), 1);
        assert_eq!(outcome.moves[0].number, "4500");
        assert_eq!(outcome.moves[0].to, "202730");
    }

    #[test]
    fn a_refusal_preserves_alternatives_and_omits_satisfied_requirements() {
        let course = |number| Requisite::Course(CourseKey::parse(number).unwrap());
        let tree = Requisite::And(vec![
            course("CS 1000"),
            Requisite::Or(vec![course("CS 2000"), course("CS 3000")]),
        ]);
        let mut placed = BTreeMap::from([
            (CourseKey::parse("CS 1000").unwrap(), 1),
            (CourseKey::parse("CS 2000").unwrap(), 2),
            (CourseKey::parse("CS 3000").unwrap(), 3),
        ]);
        let blocked = late_prerequisite(&tree, 2, &placed).unwrap();
        assert_eq!(blocked.summary(), "CS 2000 or CS 3000");
        assert_eq!(late_prerequisite(&tree, 3, &placed), None);
        placed.remove(&CourseKey::parse("CS 3000").unwrap());
        assert_eq!(late_prerequisite(&tree, 2, &placed), None);
    }

    #[test]
    fn a_planned_prerequisite_must_stay_in_an_earlier_term() {
        let fall = catalog_requiring("202710", "Fall 2026 Semester", &[]);
        let spring = catalog_requiring(
            "202730",
            "Spring 2027 Semester",
            &[
                ("CS", "3500", "20001", 540, 600, None),
                ("CS", "4500", "20002", 660, 720, Some(("CS", "3500"))),
            ],
        );
        let outcome = reorganize(
            &[
                PlanSlot {
                    term: "202710".into(),
                    courses: vec![SlotCourse {
                        subject: "CS".into(),
                        number: "4500".into(),
                        crn: None,
                    }],
                },
                PlanSlot {
                    term: "202730".into(),
                    courses: vec![SlotCourse {
                        subject: "CS".into(),
                        number: "3500".into(),
                        crn: None,
                    }],
                },
            ],
            &[fall, spring],
        );
        assert!(outcome.moves.is_empty());
        assert_eq!(outcome.unresolved.len(), 1);
        assert_eq!(outcome.unresolved[0].number, "4500");
        assert_eq!(
            outcome.unresolved[0].reason,
            "Moving CS 4500 to 202730 would break prerequisite order. CS 3500 must precede CS 4500."
        );
    }
}
