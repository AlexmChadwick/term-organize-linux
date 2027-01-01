// SPDX-License-Identifier: AGPL-3.0-only
//! Merge an in-memory edit with a `user.json` that changed after the app loaded it.
//!
//! Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.
//!
//! Plans the two sides did not both edit are kept as edited. A plan both sides edited keeps
//! the copy on disk, and the in-memory plan is saved beside it as "<name> (edited in app)".

use crate::model::{
    CourseKey, DegreePlan, DegreePlanCourse, SchedulePlan, SubstitutionChange, UserData,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub const EDITED_IN_APP: &str = " (edited in app)";

/// Combines `local` (the open app) with `disk` (the file now), using `baseline`
/// (the file when the app loaded it) to see which side edited each value.
pub fn merge(baseline: &UserData, local: &UserData, disk: &UserData) -> UserData {
    // Schedule links identify degree rows across the whole file. Fork the
    // degrees first, then redirect only the open app's side of each link.
    let mut row_ids = HashMap::new();
    let degree_plans = merge_plans(
        &baseline.degree_plans,
        &local.degree_plans,
        &disk.degree_plans,
        degree_ops(),
        |plan| fork_degree_rows(plan, &mut row_ids),
    );
    let mut schedules = std::borrow::Cow::Borrowed(local.plans.as_slice());
    if !row_ids.is_empty() {
        for plan in schedules.to_mut() {
            for row in &mut plan.courses {
                remap_row(&mut row.degree_row_id, &row_ids);
                for id in &mut row.degree_row_choices {
                    *id = row_ids.get(id).copied().unwrap_or(*id);
                }
            }
        }
    }
    let plans = merge_plans(
        &baseline.plans,
        &schedules,
        &disk.plans,
        schedule_ops(),
        |plan| {
            for row in &mut plan.courses {
                row.id = Uuid::new_v4();
            }
        },
    );
    UserData {
        version: local.version.max(disk.version),
        preferences: pick(&baseline.preferences, &local.preferences, &disk.preferences),
        saved: merge_rows(&baseline.saved, &local.saved, &disk.saved, saved_id),
        recents: merge_rows(&baseline.recents, &local.recents, &disk.recents, recent_id),
        plans,
        watchlist: merge_rows(
            &baseline.watchlist,
            &local.watchlist,
            &disk.watchlist,
            |item| item.id(),
        ),
        search_history: merge_history(
            &baseline.search_history,
            &local.search_history,
            &disk.search_history,
        ),
        degree_plans,
        dismissed_equivalences: merge_rows(
            &baseline.dismissed_equivalences,
            &local.dismissed_equivalences,
            &disk.dismissed_equivalences,
            |item| item.clone(),
        ),
        plan_revisions: std::collections::BTreeMap::new(),
    }
}

fn remap_row(link: &mut Option<Uuid>, row_ids: &HashMap<Uuid, Uuid>) {
    if let Some(id) = link {
        if let Some(replacement) = row_ids.get(id) {
            *id = *replacement;
        }
    }
}

fn fork_degree_rows(plan: &mut DegreePlan, row_ids: &mut HashMap<Uuid, Uuid>) {
    let planned = plan.terms.iter_mut().flat_map(|term| &mut term.courses);
    for row in plan.completed.iter_mut().chain(planned) {
        let old = row.id;
        row.id = Uuid::new_v4();
        row_ids.insert(old, row.id);
    }
    for substitution in &mut plan.substitutions {
        if let SubstitutionChange::CountCourse(counted) = &mut substitution.change {
            remap_row(&mut counted.row, row_ids);
        }
    }
}

/// Older versions copied a conflicting plan without giving its rows new IDs.
/// The first plan keeps them. Later copies get IDs derived from the file, so the
/// app, the MCP server and every reload agree before the repair is saved.
pub(crate) fn separate_shared_rows(data: &mut UserData) {
    let mut used: HashSet<Uuid> = data
        .degree_plans
        .iter()
        .flat_map(|plan| {
            let terms = plan.terms.iter().map(|term| term.id);
            terms.chain(degree_rows(plan).map(|row| row.id))
        })
        .collect();
    let mut kept = HashSet::new();
    let mut copies: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for plan in &mut data.degree_plans {
        let plan_id = plan.id;
        let mut term_ids = HashSet::new();
        for term in &mut plan.terms {
            if term.id.is_nil() || !term_ids.insert(term.id) {
                term.id = derived_id(plan_id, term.id, &mut used);
            }
        }
        let mut own = HashSet::new();
        let mut replaced = HashMap::new();
        let planned = plan.terms.iter_mut().flat_map(|term| &mut term.courses);
        for row in plan.completed.iter_mut().chain(planned) {
            let old = row.id;
            if !old.is_nil() && kept.insert(old) {
                own.insert(old);
                continue;
            }
            row.id = derived_id(plan_id, old, &mut used);
            if !old.is_nil() {
                copies.entry(old).or_default().push(row.id);
                replaced.entry(old).or_insert(row.id);
            }
        }
        replaced.retain(|old, _| !own.contains(old));
        for substitution in &mut plan.substitutions {
            if let SubstitutionChange::CountCourse(counted) = &mut substitution.change {
                remap_row(&mut counted.row, &replaced);
            }
        }
    }
    if !copies.is_empty() {
        relink_schedules(data, &copies);
    }
}

/// Follow a link only when the course, credits or the schedule's other links
/// leave one plan. Otherwise unlink the row and keep the choices for the user.
fn relink_schedules(data: &mut UserData, copies: &HashMap<Uuid, Vec<Uuid>>) {
    let rows: HashMap<Uuid, (Uuid, Option<&CourseKey>, f64)> = data
        .degree_plans
        .iter()
        .flat_map(|plan| {
            degree_rows(plan).map(|row| (row.id, (plan.id, row.key.as_ref(), row.credits)))
        })
        .collect();
    for schedule in &mut data.plans {
        let mut owners = HashSet::new();
        for row in &mut schedule.courses {
            let Some(id) = row.degree_row_id else {
                continue;
            };
            if let Some(others) = copies.get(&id) {
                let mut choices: Vec<Uuid> = [id].into_iter().chain(others.clone()).collect();
                narrow(&mut choices, |id| rows[id].1 == Some(&row.key));
                // Credit edits always reach both ends of a link.
                if let Some(credits) = row.credits {
                    narrow(&mut choices, |id| rows[id].2 == credits);
                }
                if choices.len() > 1 {
                    row.degree_row_id = None;
                    row.degree_row_choices = choices;
                    continue;
                }
                row.degree_row_id = Some(choices[0]);
            }
            if let Some((plan, ..)) = row.degree_row_id.and_then(|id| rows.get(&id)) {
                owners.insert(*plan);
            }
        }
        // A schedule is copied from one semester, so its rows share a plan.
        if owners.len() != 1 {
            continue;
        }
        for row in &mut schedule.courses {
            let mut choices = row.degree_row_choices.clone();
            choices.retain(|id| rows.get(id).is_some_and(|(plan, ..)| owners.contains(plan)));
            if let [id] = choices[..] {
                row.degree_row_id = Some(id);
                row.degree_row_choices.clear();
            }
        }
    }
}

fn narrow(choices: &mut Vec<Uuid>, matches: impl Fn(&Uuid) -> bool) {
    if choices.iter().any(&matches) {
        choices.retain(matches);
    }
}

fn degree_rows(plan: &DegreePlan) -> impl Iterator<Item = &DegreePlanCourse> {
    let planned = plan.terms.iter().flat_map(|term| &term.courses);
    plan.completed.iter().chain(planned)
}

fn derived_id(plan: Uuid, old: Uuid, used: &mut HashSet<Uuid>) -> Uuid {
    let mut attempt = 0u64;
    loop {
        let digest = Sha256::new()
            .chain_update(plan.as_bytes())
            .chain_update(old.as_bytes())
            .chain_update(attempt.to_le_bytes())
            .finalize();
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&digest[..16]);
        let id = uuid::Builder::from_random_bytes(bytes).into_uuid();
        if used.insert(id) {
            return id;
        }
        attempt += 1;
    }
}

fn saved_id(item: &crate::model::SavedCourse) -> String {
    format!(
        "{}|{}|{}",
        item.term_code, item.key.subject, item.key.number
    )
}

fn recent_id(item: &crate::model::RecentCourse) -> String {
    format!(
        "{}|{}|{}",
        item.term_code, item.key.subject, item.key.number
    )
}

fn pick<T: Clone + PartialEq>(baseline: &T, local: &T, disk: &T) -> T {
    // An in-memory edit wins, including when both sides changed this value.
    // Disk wins when only the file changed, and when neither side did.
    if local != baseline {
        local.clone()
    } else {
        disk.clone()
    }
}

fn merge_rows<T, K, F>(baseline: &[T], local: &[T], disk: &[T], id: F) -> Vec<T>
where
    T: Clone + PartialEq,
    K: Clone + Eq + std::hash::Hash,
    F: Fn(&T) -> K,
{
    let base_map = index_by(baseline, &id);
    let local_map = index_by(local, &id);
    let disk_map = index_by(disk, &id);
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for item in disk {
        let key = id(item);
        if !seen.insert(key.clone()) {
            continue;
        }
        let base_item = base_map.get(&key).copied();
        let local_item = local_map.get(&key).copied();
        let local_changed = local_item
            .is_some_and(|local_item| base_item.is_none_or(|base_item| base_item != local_item));
        let disk_changed = base_item.is_none_or(|base_item| base_item != item);
        if local_item.is_none() && base_item.is_some() && !disk_changed {
            continue;
        }
        let chosen = if local_changed && !disk_changed {
            local_item.unwrap_or(item)
        } else {
            item
        };
        result.push(chosen.clone());
    }
    for item in local {
        let key = id(item);
        if seen.contains(&key) {
            continue;
        }
        let base_item = base_map.get(&key).copied();
        let local_changed = base_item.is_none_or(|base_item| base_item != item);
        if base_item.is_some() && !disk_map.contains_key(&key) && !local_changed {
            continue;
        }
        result.push(item.clone());
    }
    result
}

struct PlanOps<T> {
    id: fn(&T) -> Uuid,
    name: fn(&T) -> String,
    set_name: fn(&mut T, String),
    set_id: fn(&mut T, Uuid),
    clear_primary: fn(&mut T),
}

fn schedule_ops() -> PlanOps<SchedulePlan> {
    PlanOps {
        id: |plan| plan.id,
        name: |plan| plan.name.clone(),
        set_name: |plan, name| plan.name = name,
        set_id: |plan, id| plan.id = id,
        clear_primary: |plan| plan.is_primary = false,
    }
}

fn degree_ops() -> PlanOps<DegreePlan> {
    PlanOps {
        id: |plan| plan.id,
        name: |plan| plan.name.clone(),
        set_name: |plan, name| plan.name = name,
        set_id: |plan, id| plan.id = id,
        clear_primary: |plan| plan.is_primary = false,
    }
}

fn merge_plans<T: Clone + PartialEq>(
    baseline: &[T],
    local: &[T],
    disk: &[T],
    ops: PlanOps<T>,
    mut fork_rows: impl FnMut(&mut T),
) -> Vec<T> {
    let base_map = index_by(baseline, ops.id);
    let local_map = index_by(local, ops.id);
    let mut result = Vec::new();
    let mut names = HashSet::new();
    let mut seen = HashSet::new();

    let mut add = |item: &T, fork: bool| {
        let mut copy = item.clone();
        if fork {
            (ops.set_id)(&mut copy, Uuid::new_v4());
            (ops.clear_primary)(&mut copy);
            fork_rows(&mut copy);
            let desired = format!("{}{EDITED_IN_APP}", display(&(ops.name)(&copy)));
            let unique = unique_name(&desired, &mut names);
            (ops.set_name)(&mut copy, unique);
        } else {
            names.insert((ops.name)(&copy).to_lowercase());
        }
        result.push(copy);
    };

    for item in disk {
        let key = (ops.id)(item);
        if !seen.insert(key) {
            continue;
        }
        let base_item = base_map.get(&key).copied();
        let local_item = local_map.get(&key).copied();
        let local_changed = local_item
            .is_some_and(|local_item| base_item.is_none_or(|base_item| base_item != local_item));
        let disk_changed = base_item.is_none_or(|base_item| base_item != item);
        if local_item.is_none() {
            if base_item.is_some() && !disk_changed {
                continue;
            }
            add(item, false);
            continue;
        }
        if local_changed && disk_changed && local_item.is_some_and(|local_item| local_item != item)
        {
            add(item, false);
            if let Some(local_item) = local_item {
                add(local_item, true);
            }
            continue;
        }
        if local_changed && !disk_changed {
            if let Some(local_item) = local_item {
                add(local_item, false);
            }
        } else {
            add(item, false);
        }
    }

    for item in local {
        let key = (ops.id)(item);
        if seen.contains(&key) {
            continue;
        }
        let base_item = base_map.get(&key).copied();
        let local_changed = base_item.is_none_or(|base_item| base_item != item);
        if base_item.is_some() && !local_changed {
            continue;
        }
        add(item, base_item.is_some());
    }
    result
}

fn merge_history(baseline: &[String], local: &[String], disk: &[String]) -> Vec<String> {
    if baseline == local {
        return disk.to_vec();
    }
    if baseline == disk {
        return local.to_vec();
    }
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for item in local.iter().chain(disk.iter()) {
        if item.is_empty() || !seen.insert(item.to_lowercase()) {
            continue;
        }
        result.push(item.clone());
        if result.len() == 12 {
            break;
        }
    }
    result
}

fn index_by<T, K, F>(items: &[T], id: F) -> HashMap<K, &T>
where
    K: Eq + std::hash::Hash,
    F: Fn(&T) -> K,
{
    let mut map = HashMap::new();
    for item in items {
        map.insert(id(item), item);
    }
    map
}

fn display(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        "Plan".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_name(desired: &str, used: &mut HashSet<String>) -> String {
    let mut name = desired.to_string();
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{desired} {n}");
        n += 1;
    }
    name
}
