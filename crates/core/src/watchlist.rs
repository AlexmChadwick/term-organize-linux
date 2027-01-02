//! Seat and waitlist alerts. A section alerts when it goes from no seats to some,
//! or (when asked) when a full section's waitlist gains room.

use crate::banner::{sections_with_live_seats, LiveSeat};
use crate::links::section_url;
use crate::model::*;
use crate::store::{self, FileStamp};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Seats,
    Waitlist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchlistAlert {
    pub kind: AlertKind,
    pub term_code: String,
    pub crn: String,
    pub course_key: CourseKey,
    pub course_title: String,
    pub section_name: String,
    pub seats_remaining: i32,
    pub seat_capacity: i32,
    pub waitlist_remaining: i32,
}

impl WatchlistAlert {
    pub fn title(&self) -> String {
        match self.kind {
            AlertKind::Seats => format!("Seats open in {}", self.course_key),
            AlertKind::Waitlist => format!("Waitlist spot open in {}", self.course_key),
        }
    }
    pub fn notification_title(&self) -> String {
        format!("{} · {}", self.title(), self.term_code)
    }
    /// Preserve the timer's original three fields for existing consumers.
    pub fn timer_record(&self) -> String {
        format!("alert\t{}\t{}\t{}", self.crn, self.body(), self.term_code)
    }
    pub fn body(&self) -> String {
        match self.kind {
            AlertKind::Seats => {
                let seats = if self.seat_capacity > 0 {
                    format!("{} of {} seats", self.seats_remaining, self.seat_capacity)
                } else if self.seats_remaining == 1 {
                    "1 seat".into()
                } else {
                    format!("{} seats", self.seats_remaining)
                };
                format!(
                    "{seats} in {} (CRN {}). Register soon!",
                    self.section_name, self.crn
                )
            }
            AlertKind::Waitlist => {
                let spots = if self.waitlist_remaining == 1 {
                    "1 waitlist spot".into()
                } else {
                    format!("{} waitlist spots", self.waitlist_remaining)
                };
                format!(
                    "{spots} open in {} (CRN {}). Join soon!",
                    self.section_name, self.crn
                )
            }
        }
    }
    pub fn identifier(&self) -> String {
        let kind = match self.kind {
            AlertKind::Seats => "seats",
            AlertKind::Waitlist => "waitlist",
        };
        format!("watch-{kind}-{}-{}", self.term_code, self.crn)
    }
    pub fn url(&self) -> String {
        section_url(&self.term_code, &self.crn)
    }
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub items: Vec<WatchItem>,
    pub alerts: Vec<WatchlistAlert>,
    pub missing_ids: Vec<String>,
    /// At least one requested watch accepted a result, including a missing section.
    pub applied: bool,
    /// Term codes for which fresh data was available, sorted.
    pub checked_term_codes: Vec<String>,
}

/// Availability of a watched section as of its last check (`WatchlistStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchStatus {
    Open,
    Waitlist,
    Full,
    Missing,
}

impl WatchStatus {
    pub fn of(item: &WatchItem) -> Self {
        if item.is_missing {
            Self::Missing
        } else if item.last_seats_remaining > 0 {
            Self::Open
        } else if !item.waitlist_room_unknown && item.last_waitlist_remaining > 0 {
            Self::Waitlist
        } else {
            Self::Full
        }
    }

    pub fn detail(self, item: &WatchItem) -> String {
        match self {
            Self::Open if item.seat_capacity > 0 => format!(
                "{} of {} open",
                item.last_seats_remaining, item.seat_capacity
            ),
            Self::Open => format!("{} open", item.last_seats_remaining),
            Self::Waitlist => {
                let spots = item.last_waitlist_remaining;
                let word = if spots == 1 { "spot" } else { "spots" };
                format!("Full · {spots} waitlist {word} open")
            }
            Self::Full => "Full".into(),
            Self::Missing => "No longer listed".into(),
        }
    }

    pub fn spoken_detail(self, item: &WatchItem) -> String {
        if self != Self::Open {
            return self.detail(item);
        }
        let seats = item.last_seats_remaining;
        if item.seat_capacity > 0 {
            format!("{seats} of {} seats open", item.seat_capacity)
        } else if seats == 1 {
            "1 seat open".into()
        } else {
            format!("{seats} seats open")
        }
    }
}

/// `just now`, `5 min ago`, `3 hr ago`, `yesterday`, `4 days ago` (`WatchlistFormat.ago`).
pub fn ago(then: f64, now: f64) -> String {
    let seconds = (now - then).max(0.0);
    if seconds < 60.0 {
        "just now".into()
    } else if seconds < 3_600.0 {
        format!("{} min ago", (seconds / 60.0) as i64)
    } else if seconds < 86_400.0 {
        format!("{} hr ago", (seconds / 3_600.0) as i64)
    } else {
        let days = (seconds / 86_400.0) as i64;
        if days == 1 {
            "yesterday".into()
        } else {
            format!("{days} days ago")
        }
    }
}

/// Status line for one watched section. This is the last Banner check stored on
/// the item, not the seat count frozen in the catalog snapshot.
pub fn row_line(item: &WatchItem, now: f64) -> String {
    let status = WatchStatus::of(item);
    let when = match item.last_checked_at {
        Some(then) => ago(then, now),
        None => "not checked".into(),
    };
    format!("{} · {when}", status.detail(item))
}

fn section_name(section: &LiveSeat) -> String {
    let kind = if section.class_type.is_empty() {
        "Section"
    } else {
        section.class_type.as_str()
    };
    if section.section_number.is_empty() {
        kind.to_string()
    } else {
        format!("{kind} {}", section.section_number)
    }
}

/// A failed term has no entry in live. A successful empty term has an empty entry.
pub struct Refresh {
    pub live: HashMap<String, Vec<LiveSeat>>,
    pub errors: Vec<String>,
}

impl Refresh {
    pub fn compare(&self, items: &[WatchItem], checked_at: f64) -> Outcome {
        apply(items, items, &self.live, checked_at)
    }

    /// Fetch first, then decide transitions under the same lock as the write.
    /// `None` means nothing applied to the current watches and no file was written.
    pub fn commit(
        &self,
        dir: &Path,
        requested: &[WatchItem],
        checked_at: f64,
        data: &mut UserData,
        stamp: &mut FileStamp,
    ) -> Result<Option<Vec<WatchlistAlert>>, String> {
        let (saved, alerts) = store::update_merging(dir, data, stamp, |current| {
            let outcome = apply(&current.watchlist, requested, &self.live, checked_at);
            if !outcome.applied {
                return None;
            }
            current.watchlist = outcome.items;
            Some(outcome.alerts)
        })?;
        // A skipped check can adopt another writer's check when the caller
        // has no pending edits of its own (such as a newer folder import).
        if alerts.is_some() || data == &stamp.baseline {
            *data = saved.baseline.clone();
            *stamp = saved;
        }
        Ok(alerts)
    }
}

/// Fetch each term independently. A CRN only identifies a section within its term.
pub fn fetch(
    items: &[WatchItem],
    snapshot_term: &str,
    snapshot: &[CourseSection],
    mut lookup: impl FnMut(&str, &[(String, String)]) -> Result<Vec<LiveSeat>, String>,
) -> Refresh {
    let mut terms = BTreeMap::new();
    for item in items {
        terms
            .entry(item.term_code.as_str())
            .or_insert_with(Vec::new)
            .push((item.crn.clone(), item.course_key.clone()));
    }
    let mut live = HashMap::new();
    let mut errors = Vec::new();
    for (term, pairs) in terms {
        let mut keys: Vec<_> = pairs
            .iter()
            .map(|(_, key)| (key.subject.clone(), key.number.clone()))
            .collect();
        keys.sort();
        keys.dedup();
        match lookup(term, &keys) {
            Ok(seats) => {
                let sections = if term == snapshot_term { snapshot } else { &[] };
                let seats = sections_with_live_seats(sections, &pairs, seats);
                for item in items.iter().filter(|item| item.term_code == term) {
                    if find_seat(item, &seats).is_some_and(|seat| lost_queue(item, seat)) {
                        errors.push(format!(
                            "{term} (Banner omitted the waitlist for CRN {})",
                            item.crn
                        ));
                    }
                }
                live.insert(term.to_owned(), seats);
            }
            Err(error) => errors.push(format!("{term} ({error})")),
        }
    }
    Refresh { live, errors }
}

/// `live` maps term code to the sections fetched for that term. Terms absent from the map are left alone.
pub fn compare(
    items: &[WatchItem],
    live: &HashMap<String, Vec<CourseSection>>,
    checked_at: f64,
) -> Outcome {
    let live = live
        .iter()
        .map(|(term, rows)| (term.clone(), rows.iter().map(LiveSeat::from).collect()))
        .collect();
    apply(items, items, &live, checked_at)
}

fn matches_request(item: &WatchItem, requested: &[WatchItem]) -> bool {
    requested
        .iter()
        .any(|w| w.same_watch(item) && w.last_checked_at == item.last_checked_at)
}

fn find_seat<'a>(item: &WatchItem, seats: &'a [LiveSeat]) -> Option<&'a LiveSeat> {
    seats
        .iter()
        .find(|s| s.crn == item.crn && s.course_key == item.course_key)
}

/// A queue held this section's seats, and the response says nothing about it.
/// That is a failed check of the section, not evidence that the queue cleared.
fn lost_queue(item: &WatchItem, seat: &LiveSeat) -> bool {
    item.had_queue() && seat.waitlist_count.is_none()
}

/// Apply a background check to watches still present and unchanged since dispatch.
/// Keep current notification preferences, and leave unchecked watches as they were.
pub fn apply(
    items: &[WatchItem],
    requested: &[WatchItem],
    live: &HashMap<String, Vec<LiveSeat>>,
    checked_at: f64,
) -> Outcome {
    let mut next = Vec::new();
    let mut alerts = Vec::new();
    let mut missing = Vec::new();
    let mut applied = false;
    let mut checked_term_codes: Vec<String> = live.keys().cloned().collect();
    checked_term_codes.sort();
    for item in items {
        let Some(sections) = live.get(&item.term_code) else {
            next.push(item.clone());
            continue;
        };
        if !matches_request(item, requested) {
            next.push(item.clone());
            continue;
        }
        let Some(section) = find_seat(item, sections) else {
            let mut kept = item.clone();
            kept.last_checked_at = Some(checked_at);
            kept.is_missing = true;
            applied = true;
            missing.push(kept.id());
            next.push(kept);
            continue;
        };
        if lost_queue(item, section) {
            next.push(item.clone());
            continue;
        }
        applied = true;
        let seats = section.open_seats();
        let wait = section.waitlist_remaining;
        let seat_alert = item.last_seats_remaining <= 0 && seats > 0;
        let wait_alert = item.notify_on_waitlist
            && !seat_alert
            && seats <= 0
            && item.last_waitlist_remaining <= 0
            && wait.is_some_and(|room| room > 0);
        if seat_alert || wait_alert {
            alerts.push(WatchlistAlert {
                kind: if seat_alert {
                    AlertKind::Seats
                } else {
                    AlertKind::Waitlist
                },
                term_code: item.term_code.clone(),
                crn: item.crn.clone(),
                course_key: item.course_key.clone(),
                course_title: item.course_title.clone(),
                section_name: if section.section_number.is_empty() && !item.section_label.is_empty()
                {
                    format!("Section {}", item.section_label)
                } else {
                    section_name(section)
                },
                seats_remaining: seats,
                seat_capacity: section.seat_capacity,
                waitlist_remaining: wait.unwrap_or(item.last_waitlist_remaining),
            });
        }
        let mut updated = item.clone();
        updated.last_seats_remaining = seats;
        updated.waitlist_room_unknown = wait.is_none();
        if let Some(room) = wait {
            updated.last_waitlist_remaining = room;
        }
        if section.waitlist_count.is_some() {
            updated.last_waitlist_count = section.waitlist_count;
        }
        updated.is_missing = false;
        updated.seat_capacity = section.seat_capacity;
        updated.last_checked_at = Some(checked_at);
        if seat_alert || wait_alert {
            updated.last_notified_at = Some(checked_at);
        }
        next.push(updated);
    }
    Outcome {
        items: next,
        alerts,
        missing_ids: missing,
        applied,
        checked_term_codes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(seats: i32, capacity: i32, checked: Option<f64>) -> WatchItem {
        WatchItem {
            term_code: "202710".into(),
            crn: "12726".into(),
            course_key: CourseKey {
                subject: "CS".into(),
                number: "3000".into(),
            },
            course_title: "Algorithms and Data".into(),
            section_label: "01".into(),
            added_at: 0.0,
            last_seats_remaining: seats,
            last_waitlist_remaining: 0,
            last_waitlist_count: None,
            waitlist_room_unknown: false,
            seat_capacity: capacity,
            last_checked_at: checked,
            is_missing: false,
            notify_on_waitlist: false,
            last_notified_at: None,
        }
    }

    #[test]
    fn row_line_uses_the_last_check_not_an_older_snapshot() {
        assert_eq!(
            row_line(&item(4, 42, Some(1_000.0)), 1_030.0),
            "4 of 42 open · just now"
        );
        assert_eq!(row_line(&item(0, 40, None), 1_000.0), "Full · not checked");
        assert_eq!(
            row_line(
                &WatchItem {
                    is_missing: true,
                    ..item(4, 42, Some(1_000.0))
                },
                90_000.0
            ),
            "No longer listed · yesterday"
        );
    }

    fn live_seat(queued: i32) -> LiveSeat {
        LiveSeat {
            course_key: CourseKey::parse("CS 3000").unwrap(),
            crn: "12726".into(),
            section_number: String::new(),
            class_type: String::new(),
            seats_remaining: 2,
            seat_capacity: 42,
            waitlist_count: Some(queued),
            waitlist_capacity: 10,
            waitlist_remaining: Some(10 - queued),
        }
    }

    #[test]
    fn saving_and_reloading_does_not_change_a_pending_watch_identity() {
        // The default JSON parser rounded this timestamp to the adjacent f64.
        let time = 1_798_706_669.253_656_1;
        let requested = [WatchItem {
            added_at: time,
            ..item(0, 42, Some(time))
        }];
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let data = UserData {
            watchlist: requested.to_vec(),
            ..UserData::default()
        };
        store::save_user(&dir, &data).unwrap();
        let (mut timer, mut stamp) = store::load_stamped_checked(&dir).unwrap();
        assert_eq!(timer.watchlist, requested);
        let check = fetch(&requested, "", &[], |_, _| Ok(vec![live_seat(0)]));
        let alerts = check
            .commit(&dir, &requested, time + 1., &mut timer, &mut stamp)
            .unwrap()
            .expect("watch still matches after reload");
        assert_eq!(alerts.len(), 1);
        assert_eq!(store::load_user_checked(&dir).unwrap(), timer);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pending_check_respects_another_readers_removal_replacement_and_opt_out() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut original = UserData::default();
        for crn in ["1", "2", "3"] {
            original.watchlist.push(WatchItem {
                crn: crn.into(),
                notify_on_waitlist: true,
                is_missing: true,
                ..item(0, 42, Some(1.))
            });
        }
        store::save_user(&dir, &original).unwrap();
        let (mut timer, mut timer_stamp) = store::load_stamped(&dir);
        let requested = timer.watchlist.clone();
        let result = fetch(&requested, "", &[], |_, _| {
            Ok(requested
                .iter()
                .map(|w| LiveSeat {
                    crn: w.crn.clone(),
                    ..live_seat(3)
                })
                .collect())
        });
        let (mut desktop, desktop_stamp) = store::load_stamped(&dir);
        desktop.remove_watch("202710|1");
        desktop.watchlist[0].added_at = 2.;
        desktop.set_watch_waitlist("202710|3", false);
        desktop.create_plan("New plan", "202710");
        store::save_merging(&dir, &desktop, &desktop_stamp).unwrap();

        let alerts = result
            .commit(&dir, &requested, 3., &mut timer, &mut timer_stamp)
            .unwrap()
            .unwrap();
        assert!(alerts.is_empty());
        assert_eq!(timer.watchlist.len(), 2);
        assert_eq!(timer.watchlist[0], desktop.watchlist[0]);
        let continued = &timer.watchlist[1];
        assert_eq!(continued.crn, "3");
        assert!(!continued.notify_on_waitlist);
        assert!(!continued.is_missing);
        assert_eq!(continued.last_waitlist_remaining, 7);
        assert_eq!(continued.last_checked_at, Some(3.));
        assert_eq!(continued.last_notified_at, None);
        assert_eq!(timer.plans, desktop.plans);
        assert_eq!(timer, store::load_user_checked(&dir).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn desktop_edits_survive_a_check_that_won_the_lock_first() {
        let original = UserData {
            watchlist: vec![WatchItem {
                notify_on_waitlist: true,
                ..item(0, 42, Some(1.))
            }],
            ..UserData::default()
        };
        let mut checked = original.clone();
        checked.watchlist[0].last_checked_at = Some(2.);
        checked.watchlist[0].last_seats_remaining = 2;
        let mut desktop = original.clone();
        desktop.watchlist[0].notify_on_waitlist = false;
        let saved = crate::merge::merge(&original, &desktop, &checked);
        assert!(!saved.watchlist[0].notify_on_waitlist);
        assert_eq!(saved.watchlist[0].last_seats_remaining, 2);
        desktop.watchlist.clear();
        assert!(crate::merge::merge(&original, &desktop, &checked)
            .watchlist
            .is_empty());
        assert!(crate::merge::merge(&original, &checked, &desktop)
            .watchlist
            .is_empty());
        checked.watchlist[0].added_at = 3.;
        assert_eq!(
            crate::merge::merge(&original, &desktop, &checked).watchlist,
            checked.watchlist
        );
    }

    #[test]
    fn simultaneous_readers_commit_once_after_owner_crash() {
        const OWNER_DIR: &str = "TERMORGANIZE_TEST_LOCK_OWNER";
        if let Some(dir) = std::env::var_os(OWNER_DIR) {
            let _owner = store::UserLock::acquire(Path::new(&dir)).unwrap();
            std::process::exit(42);
        }
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let original = UserData {
            watchlist: vec![item(0, 42, Some(1.))],
            ..UserData::default()
        };
        store::save_user(&dir, &original).unwrap();
        let owner = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "watchlist::tests::simultaneous_readers_commit_once_after_owner_crash",
            ])
            .env(OWNER_DIR, &dir)
            .status()
            .unwrap();
        assert_eq!(owner.code(), Some(42));
        assert!(dir.join("user.json.lock").is_file());
        let barrier = std::sync::Barrier::new(2);
        let reader = |time| {
            let (mut data, mut stamp) = store::load_stamped(&dir);
            let requested = data.watchlist.clone();
            let result = fetch(&requested, "", &[], |_, _| Ok(vec![live_seat(0)]));
            barrier.wait();
            let alerts = result
                .commit(&dir, &requested, time, &mut data, &mut stamp)
                .unwrap();
            (data, alerts.unwrap_or_default())
        };
        let ((first, mut alerts), (second, other)) = std::thread::scope(|scope| {
            let a = scope.spawn(|| reader(2.));
            let b = scope.spawn(|| reader(3.));
            (a.join().unwrap(), b.join().unwrap())
        });
        alerts.extend(other);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].kind, AlertKind::Seats);
        assert_eq!(first, second);
        assert_eq!(first, store::load_user_checked(&dir).unwrap());
        let saved = &first.watchlist[0];
        assert_eq!(saved.last_seats_remaining, 2);
        assert_eq!(saved.last_notified_at, saved.last_checked_at);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queue_failure_and_recovery_alert_once_per_opening() {
        let mut watch = item(0, 42, Some(1.0));
        watch.notify_on_waitlist = true;
        let mut items = vec![watch];
        for (time, queued, expected) in [
            (2., Some(3), Some(AlertKind::Waitlist)),
            (3., None, None),
            (4., Some(2), None),
            (5., Some(0), Some(AlertKind::Seats)),
            (6., None, None),
            (7., Some(0), None),
            (8., Some(10), None),
            (9., Some(0), Some(AlertKind::Seats)),
        ] {
            let result = fetch(&items, "", &[], |_, _| {
                queued.map(|n| vec![live_seat(n)]).ok_or("offline".into())
            });
            let outcome = result.compare(&items, time);
            assert_eq!(
                outcome
                    .alerts
                    .iter()
                    .map(|a| a.kind.clone())
                    .collect::<Vec<_>>(),
                expected.iter().cloned().collect::<Vec<_>>()
            );
            if queued.is_none() {
                assert_eq!(outcome.items, items);
            }
            assert_eq!(
                outcome.items[0].last_notified_at,
                expected.map(|_| time).or(items[0].last_notified_at)
            );
            items = outcome.items;
        }
    }

    #[test]
    fn timer_records_distinguish_a_reused_crn_after_the_original_fields() {
        let first = item(0, 42, Some(1.));
        let mut second = first.clone();
        second.term_code = "202730".into();
        let items = [first, second];
        let result = fetch(&items, "", &[], |_, _| Ok(vec![live_seat(0)]));
        let alerts = result.compare(&items, 2.).alerts;
        assert_eq!(alerts.len(), 2);
        let prefix = format!("alert\t12726\t{}", alerts[0].body());
        assert_eq!(alerts[0].timer_record(), format!("{prefix}\t202710"));
        assert_eq!(alerts[1].timer_record(), format!("{prefix}\t202730"));
    }

    #[test]
    fn partial_check_keeps_missing_status_and_isolates_reused_crns() {
        let mut first = item(0, 42, Some(1.0));
        first.is_missing = true;
        let mut second = first.clone();
        second.term_code = "202730".into();
        second.section_label = "09".into();
        let snapshot = serde_json::from_value(serde_json::json!({
            "crn":"12726","subject":"CS","number":"3000","sectionNumber":"01"
        }))
        .unwrap();
        let items = vec![first.clone(), second.clone()];
        let result = fetch(&items, "202710", &[snapshot], |term, _| {
            if term == "202710" {
                Err("offline".into())
            } else {
                Ok(vec![live_seat(0)])
            }
        });
        assert_eq!(result.errors, ["202710 (offline)"]);
        let outcome = apply(&items, &items, &result.live, 2.);
        assert_eq!(outcome.checked_term_codes, ["202730"]);
        assert_eq!(outcome.items[0], first);
        assert!(!outcome.items[1].is_missing);
        assert_eq!(outcome.alerts.len(), 1);
        assert_eq!(outcome.alerts[0].term_code, second.term_code);
        assert_eq!(outcome.alerts[0].section_name, "Section 09");
        let recovered = fetch(&items, "", &[], |_, _| Ok(vec![live_seat(0)]));
        let again = recovered.compare(&outcome.items, 3.);
        assert!(again.items.iter().all(|item| !item.is_missing));
        assert_eq!(again.alerts.len(), 1);
        assert_eq!(again.alerts[0].term_code, first.term_code);
    }

    #[test]
    fn pending_check_skips_new_replaced_and_more_recently_checked_watches() {
        let original = item(0, 42, Some(1.));
        let requested = vec![original.clone()];
        let mut current = vec![original.clone(), original.clone(), original];
        current[0].crn = "99999".into();
        current[1].added_at = 2.;
        current[2].last_checked_at = Some(2.);
        let live = HashMap::from([("202710".to_string(), vec![])]);
        let outcome = apply(&current, &requested, &live, 3.);
        assert_eq!(outcome.items, current);
        assert!(!outcome.applied);
    }

    #[test]
    fn seats_behind_a_waitlist_do_not_alert() {
        let section = |count: i32| -> CourseSection {
            serde_json::from_value(serde_json::json!({
                "crn": "12726", "subject": "CS", "number": "3000",
                "seatCapacity": 42, "seatsRemaining": 2,
                "waitlistCapacity": 10, "waitlistCount": count,
            }))
            .unwrap()
        };
        let run = |count: i32| {
            let live = HashMap::from([("202710".to_string(), vec![section(count)])]);
            compare(&[item(0, 42, Some(1.0))], &live, 2.0)
        };
        assert!(run(3).alerts.is_empty());
        assert_eq!(run(3).items[0].last_seats_remaining, 0);
        assert_eq!(run(0).alerts.len(), 1);
    }
}
