use super::degree::{CourseEquivalence, DegreePlan, RequirementSubstitution};
use super::preferences::SchedulePreferences;
use super::section::{CourseKey, CourseSection, DaySet};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCourse {
    pub term_code: String,
    pub key: CourseKey,
    #[serde(default)]
    pub saved_at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentCourse {
    pub term_code: String,
    pub key: CourseKey,
    #[serde(default)]
    pub viewed_at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleFilters {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_start: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_end: Option<i32>,
    #[serde(default)]
    pub free_days: DaySet,
    #[serde(default = "yes")]
    pub include_honors: bool,
    #[serde(default = "yes")]
    pub include_online: bool,
    #[serde(default)]
    pub hide_full_sections: bool,
    #[serde(default)]
    pub min_seats: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campus: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub course_count: Option<i32>,
}

fn yes() -> bool {
    true
}

impl Default for ScheduleFilters {
    fn default() -> Self {
        Self {
            earliest_start: None,
            latest_end: None,
            free_days: DaySet(0),
            include_honors: true,
            include_online: true,
            hide_full_sections: false,
            min_seats: 0,
            campus: None,
            course_count: None,
        }
    }
}

impl ScheduleFilters {
    pub fn active_count(&self) -> i32 {
        let mut n = 0;
        if self.earliest_start.is_some() {
            n += 1;
        }
        if self.latest_end.is_some() {
            n += 1;
        }
        if !self.free_days.is_empty() {
            n += 1;
        }
        if !self.include_honors {
            n += 1;
        }
        if !self.include_online {
            n += 1;
        }
        if self.hide_full_sections || self.min_seats > 0 {
            n += 1;
        }
        if self.campus.is_some() {
            n += 1;
        }
        if self.course_count.is_some() {
            n += 1;
        }
        n
    }
}

pub const PALETTE_COUNT: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanCourse {
    /// Row identity within a schedule. Missing ids load as nil and are assigned by `SchedulePlan`.
    #[serde(default = "Uuid::nil")]
    pub id: Uuid,
    pub key: CourseKey,
    #[serde(default = "yes")]
    pub is_required: bool,
    #[serde(default, alias = "excludedCrns", rename = "excludedCRNs")]
    pub excluded_crns: HashSet<String>,
    #[serde(default)]
    pub color_index: i32,
    /// Section the user picked. Empty means the schedule may choose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_crn: Option<String>,
    /// Degree-plan row this schedule row was copied from, when sync created it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub degree_row_id: Option<Uuid>,
    /// Credits chosen for this row. Absent on older files and on fixed-credit rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "SchedulePlanData")]
pub struct SchedulePlan {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub name: String,
    pub term_code: String,
    #[serde(default)]
    pub courses: Vec<PlanCourse>,
    #[serde(default)]
    pub selected_crns: Vec<String>,
    #[serde(default)]
    pub filters: ScheduleFilters,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<SchedulePreferences>,
    #[serde(default)]
    pub favorite_combinations: Vec<Vec<String>>,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub updated_at: f64,
}

impl From<SchedulePlanData> for SchedulePlan {
    fn from(d: SchedulePlanData) -> Self {
        let mut plan = SchedulePlan {
            id: d.id,
            name: d.name,
            term_code: d.term_code,
            courses: d.courses,
            selected_crns: d.selected_crns,
            filters: d.filters,
            preferences: d.preferences,
            favorite_combinations: d.favorite_combinations,
            is_primary: d.is_primary,
            created_at: d.created_at,
            updated_at: d.updated_at,
        };
        plan.normalize_row_ids();
        plan
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchedulePlanData {
    #[serde(default = "Uuid::new_v4")]
    id: Uuid,
    name: String,
    term_code: String,
    #[serde(default)]
    courses: Vec<PlanCourse>,
    #[serde(default)]
    selected_crns: Vec<String>,
    #[serde(default)]
    filters: ScheduleFilters,
    #[serde(default)]
    preferences: Option<SchedulePreferences>,
    #[serde(default)]
    favorite_combinations: Vec<Vec<String>>,
    #[serde(default)]
    is_primary: bool,
    #[serde(default)]
    created_at: f64,
    #[serde(default)]
    updated_at: f64,
}

fn derived_row_id(plan: Uuid, position: u64, attempt: u64) -> Uuid {
    // FNV-1a over the plan id, position and attempt, run twice for 16 bytes.
    let mut bytes = [0u8; 16];
    for (half, chunk) in bytes.chunks_mut(8).enumerate() {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ half as u64;
        for byte in plan
            .as_bytes()
            .iter()
            .copied()
            .chain(position.to_le_bytes())
            .chain(attempt.to_le_bytes())
        {
            hash = (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
        }
        chunk.copy_from_slice(&hash.to_le_bytes());
    }
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

impl SchedulePlan {
    /// Gives every row a unique id. Empty or repeated ids are reassigned from the
    /// plan id and row position, so the same file always loads the same ids.
    pub fn normalize_row_ids(&mut self) {
        // Ids that stay: the first occurrence of each nonempty id. Collect them
        // before reassigning so a new id never lands on a later row's kept id.
        let mut used = HashSet::new();
        let keep: Vec<bool> = self
            .courses
            .iter()
            .map(|row| !row.id.is_nil() && used.insert(row.id))
            .collect();
        for (position, row) in self.courses.iter_mut().enumerate() {
            if keep[position] {
                continue;
            }
            let mut attempt = 0u64;
            loop {
                let id = derived_row_id(self.id, position as u64, attempt);
                attempt += 1;
                if used.insert(id) {
                    row.id = id;
                    break;
                }
            }
        }
    }
    pub fn contains(&self, key: &CourseKey) -> bool {
        self.courses.iter().any(|c| &c.key == key)
    }
    pub fn next_color_index(&self) -> i32 {
        let used: HashSet<i32> = self.courses.iter().map(|c| c.color_index).collect();
        (0..PALETTE_COUNT as i32)
            .find(|i| !used.contains(i))
            .unwrap_or(self.courses.len() as i32 % PALETTE_COUNT as i32)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchItem {
    pub term_code: String,
    pub crn: String,
    pub course_key: CourseKey,
    #[serde(default)]
    pub course_title: String,
    #[serde(default)]
    pub section_label: String,
    #[serde(default)]
    pub added_at: f64,
    #[serde(default)]
    pub last_seats_remaining: i32,
    #[serde(default)]
    pub last_waitlist_remaining: i32,
    /// The last check could not verify room. Keep the previous number for
    /// alert comparisons only, including across restarts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waitlist_room_unknown: bool,
    /// People queued at the last check that reported a queue. Files saved
    /// before this was recorded have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_waitlist_count: Option<i32>,
    #[serde(default)]
    pub seat_capacity: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<f64>,
    /// The check at `last_checked_at` succeeded but did not list the section.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_missing: bool,
    #[serde(default)]
    pub notify_on_waitlist: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_notified_at: Option<f64>,
}

impl WatchItem {
    pub fn id(&self) -> String {
        format!("{}|{}", self.term_code, self.crn)
    }

    /// Removing and adding the same section starts a new watch.
    pub(crate) fn same_watch(&self, other: &Self) -> bool {
        self.term_code == other.term_code
            && self.crn == other.crn
            && self.course_key == other.course_key
            && self.added_at == other.added_at
    }

    /// Whether the last reported queue still holds this section's seats. Older
    /// files only recorded waitlist room, which still shows a waitlist exists.
    pub(crate) fn had_queue(&self) -> bool {
        self.last_waitlist_count
            .map_or(self.last_waitlist_remaining > 0, |count| count > 0)
    }

    /// A new watch for `section`, seeded from its open seats so a section held
    /// by a queue starts as not open. The caller sets term, title and time.
    pub fn seed(section: &CourseSection) -> Self {
        Self {
            term_code: String::new(),
            crn: section.crn.clone(),
            course_key: section.course_key(),
            course_title: String::new(),
            section_label: section.section_number.clone(),
            added_at: 0.0,
            last_seats_remaining: section.open_seats(),
            last_waitlist_remaining: section.waitlist_remaining,
            waitlist_room_unknown: false,
            last_waitlist_count: Some(section.waitlist_count),
            seat_capacity: section.seat_capacity,
            last_checked_at: None,
            is_missing: false,
            notify_on_waitlist: false,
            last_notified_at: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_term_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_campus: Option<String>,
    #[serde(default)]
    pub has_completed_onboarding: bool,
    #[serde(default)]
    pub show_weekends: bool,
    #[serde(default = "yes")]
    pub auto_refresh_seats: bool,
    #[serde(default = "yes")]
    pub background_refresh_enabled: bool,
    #[serde(default = "hour8")]
    pub calendar_start_hour: i32,
    #[serde(default = "hour21")]
    pub calendar_end_hour: i32,
    /// Minutes between seat checks while the app is open. Default 15.
    #[serde(default = "fifteen")]
    pub seat_check_minutes: i32,
    /// Linux stand-in for iCloud: a folder the merge engine syncs with. Off by default.
    #[serde(default)]
    pub folder_sync_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_sync_path: Option<String>,
    /// `default`, `light`, or `dark`. Missing means follow the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_scheme: Option<String>,
    /// Student name and ID stay out of exports unless this is on.
    #[serde(default)]
    pub include_student_in_export: bool,
}

fn hour8() -> i32 {
    8
}
fn hour21() -> i32 {
    21
}
fn fifteen() -> i32 {
    15
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            selected_term_code: None,
            preferred_campus: None,
            has_completed_onboarding: false,
            show_weekends: false,
            auto_refresh_seats: true,
            background_refresh_enabled: true,
            calendar_start_hour: 8,
            calendar_end_hour: 21,
            seat_check_minutes: 15,
            folder_sync_enabled: false,
            folder_sync_path: None,
            color_scheme: None,
            include_student_in_export: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserData {
    #[serde(default = "one")]
    pub version: i32,
    #[serde(default)]
    pub preferences: AppPreferences,
    #[serde(default)]
    pub saved: Vec<SavedCourse>,
    #[serde(default)]
    pub recents: Vec<RecentCourse>,
    #[serde(default)]
    pub plans: Vec<SchedulePlan>,
    #[serde(default)]
    pub watchlist: Vec<WatchItem>,
    #[serde(default)]
    pub search_history: Vec<String>,
    #[serde(default)]
    pub degree_plans: Vec<DegreePlan>,
    /// Dismissed equivalence-suggestion pair ids.
    #[serde(default)]
    pub dismissed_equivalences: Vec<String>,
    /// Optimistic concurrency counters for degree plans, keyed by plan id.
    /// A missing or zero id means revision 1. The app and the MCP server share this map.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plan_revisions: BTreeMap<String, u64>,
}

pub const USER_FILE_VERSION: i32 = 1;

fn one() -> i32 {
    USER_FILE_VERSION
}

impl Default for UserData {
    fn default() -> Self {
        Self {
            version: USER_FILE_VERSION,
            preferences: AppPreferences::default(),
            saved: vec![],
            recents: vec![],
            plans: vec![],
            watchlist: vec![],
            search_history: vec![],
            degree_plans: vec![],
            dismissed_equivalences: vec![],
            plan_revisions: BTreeMap::new(),
        }
    }
}

impl UserData {
    pub fn set_watch_waitlist(&mut self, id: &str, on: bool) {
        if let Some(item) = self.watchlist.iter_mut().find(|w| w.id() == id) {
            item.notify_on_waitlist = on;
        }
    }

    pub fn remove_watch(&mut self, id: &str) {
        self.watchlist.retain(|w| w.id() != id);
    }

    /// Decode lists item by item so one unreadable entry does not drop the rest.
    pub fn from_json_lossy(text: &str) -> Self {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
            return Self::default();
        };
        let obj = value.as_object();
        let mut data = Self::default();
        if let Some(v) = obj.and_then(|o| o.get("version")).and_then(|v| v.as_i64()) {
            data.version = v as i32;
        }
        if let Some(p) = obj.and_then(|o| o.get("preferences")) {
            if let Ok(p) = serde_json::from_value(p.clone()) {
                data.preferences = p;
            }
        }
        data.saved = decode_each(obj.and_then(|o| o.get("saved")));
        data.recents = decode_each(obj.and_then(|o| o.get("recents")));
        data.plans = decode_each(obj.and_then(|o| o.get("plans")));
        data.watchlist = decode_each(obj.and_then(|o| o.get("watchlist")));
        data.search_history = decode_each(obj.and_then(|o| o.get("searchHistory")));
        data.degree_plans = decode_each(obj.and_then(|o| o.get("degreePlans")));
        data.dismissed_equivalences = decode_each(obj.and_then(|o| o.get("dismissedEquivalences")));
        if let Some(map) = obj
            .and_then(|o| o.get("planRevisions"))
            .and_then(|v| v.as_object())
        {
            for (id, value) in map {
                if let Some(revision) = value.as_u64() {
                    data.plan_revisions.insert(id.clone(), revision);
                }
            }
        }
        data
    }
}

impl UserData {
    pub fn add_degree_plan(&mut self, mut plan: DegreePlan) -> Uuid {
        if !self.degree_plans.iter().any(|p| p.is_primary) {
            plan.is_primary = true;
        } else if plan.is_primary {
            for existing in &mut self.degree_plans {
                existing.is_primary = false;
            }
        }
        let id = plan.id;
        self.degree_plans.push(plan);
        id
    }

    pub fn set_primary_degree_plan(&mut self, id: Uuid) {
        if !self.degree_plans.iter().any(|p| p.id == id) {
            return;
        }
        for plan in &mut self.degree_plans {
            plan.is_primary = plan.id == id;
        }
    }

    pub fn delete_degree_plan(&mut self, id: Uuid) {
        self.degree_plans.retain(|p| p.id != id);
        if !self.degree_plans.iter().any(|p| p.is_primary) {
            if let Some(plan) = self.degree_plans.first_mut() {
                plan.is_primary = true;
            }
        }
    }

    pub fn primary_degree_plan(&self) -> Option<&DegreePlan> {
        self.degree_plans.iter().find(|p| p.is_primary)
    }

    /// Whether a plan for the term already holds the course, or the given section.
    /// `UserDataStore.courseIsInSchedule`: plans of that term only. A CRN counts when a
    /// plan's selected CRNs contain it; otherwise the plan must contain the course.
    pub fn course_is_in_schedule(
        &self,
        term_code: &str,
        key: &CourseKey,
        crn: Option<&str>,
    ) -> bool {
        let plans = self.plans.iter().filter(|plan| plan.term_code == term_code);
        if let Some(crn) = crn {
            plans
                .into_iter()
                .any(|plan| plan.selected_crns.iter().any(|item| item == crn))
        } else {
            plans.into_iter().any(|plan| plan.contains(key))
        }
    }

    /// The first plan of a term is the primary schedule (`UserDataStore.createPlan`).
    pub fn create_plan(&mut self, name: &str, term_code: &str) -> SchedulePlan {
        let plan = SchedulePlan {
            id: Uuid::new_v4(),
            name: name.to_string(),
            term_code: term_code.to_string(),
            courses: Vec::new(),
            selected_crns: Vec::new(),
            filters: ScheduleFilters::default(),
            preferences: None,
            favorite_combinations: Vec::new(),
            is_primary: !self.plans.iter().any(|plan| plan.term_code == term_code),
            created_at: 0.0,
            updated_at: 0.0,
        };
        self.plans.push(plan.clone());
        plan
    }

    /// Adds a course to a plan. Returns false if it was already there (`UserDataStore.addCourse`).
    pub fn add_course(&mut self, key: CourseKey, plan_id: Uuid) -> bool {
        let Some(plan) = self.plans.iter_mut().find(|plan| plan.id == plan_id) else {
            return false;
        };
        if plan.contains(&key) {
            return false;
        }
        let color_index = plan.next_color_index();
        plan.courses.push(PlanCourse {
            id: uuid::Uuid::new_v4(),
            key,
            is_required: true,
            excluded_crns: HashSet::new(),
            color_index,
            pinned_crn: None,
            degree_row_id: None,
            credits: None,
        });
        true
    }

    pub fn update_plan(&mut self, id: Uuid, change: impl FnOnce(&mut SchedulePlan)) {
        if let Some(plan) = self.plans.iter_mut().find(|plan| plan.id == id) {
            change(plan);
        }
    }

    pub fn add_schedule(&mut self, mut plan: SchedulePlan) -> Uuid {
        if !self
            .plans
            .iter()
            .any(|p| p.is_primary && p.term_code == plan.term_code)
        {
            plan.is_primary = true;
        } else if plan.is_primary {
            for existing in &mut self.plans {
                if existing.term_code == plan.term_code {
                    existing.is_primary = false;
                }
            }
        }
        let id = plan.id;
        self.plans.push(plan);
        id
    }
}

fn decode_each<T: for<'de> Deserialize<'de>>(value: Option<&serde_json::Value>) -> Vec<T> {
    let Some(arr) = value.and_then(|v| v.as_array()) else {
        return vec![];
    };
    arr.iter()
        .filter_map(|item| serde_json::from_value(item.clone()).ok())
        .collect()
}

/// Re-export so user data mentions these types exist for the compiler.
pub type _Eq = CourseEquivalence;
pub type _Sub = RequirementSubstitution;

#[cfg(test)]
mod watch_seed_tests {
    use super::*;

    fn section(seats: i32, wait_count: i32) -> CourseSection {
        serde_json::from_value(serde_json::json!({
            "crn": "39766", "subject": "INAM", "number": "1925",
            "sectionNumber": "01", "seatCapacity": 15, "seatsRemaining": seats,
            "waitlistCapacity": 10, "waitlistCount": wait_count,
            "waitlistRemaining": 10 - wait_count,
        }))
        .unwrap()
    }

    #[test]
    fn watch_actions_only_affect_the_selected_term() {
        let mut data = UserData::default();
        for term in ["202710", "202730"] {
            data.watchlist.push(WatchItem {
                term_code: term.into(),
                ..WatchItem::seed(&section(0, 2))
            });
        }
        let first = data.watchlist[0].clone();
        let id = data.watchlist[1].id();
        data.set_watch_waitlist(&id, true);
        assert!(data.watchlist[1].notify_on_waitlist);
        assert_eq!(data.watchlist[0], first);
        data.remove_watch(&id);
        assert_eq!(data.watchlist, [first]);
    }

    #[test]
    fn seed_uses_open_seats_not_raw_seats() {
        assert_eq!(WatchItem::seed(&section(3, 2)).last_seats_remaining, 0);
        let open = WatchItem::seed(&section(3, 0));
        assert_eq!(open.last_seats_remaining, 3);
        assert_eq!(
            (
                open.crn.as_str(),
                open.section_label.as_str(),
                open.seat_capacity
            ),
            ("39766", "01", 15)
        );
        assert_eq!(open.last_waitlist_remaining, 10);
    }
}
