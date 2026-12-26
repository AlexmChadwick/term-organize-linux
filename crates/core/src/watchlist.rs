//! Seat and waitlist alerts. A section alerts when it goes from no seats to some,
//! or (when asked) when a full section's waitlist gains room.

use crate::banner::{sections_with_live_seats, LiveSeat};
use crate::links::section_url;
use crate::model::*;
use std::collections::{BTreeMap, HashMap, HashSet};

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
    pub fn of(item: &WatchItem, is_missing: bool) -> Self {
        if is_missing {
            Self::Missing
        } else if item.last_seats_remaining > 0 {
            Self::Open
        } else if item.last_waitlist_remaining > 0 {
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
pub fn row_line(item: &WatchItem, missing: bool, now: f64) -> String {
    let status = WatchStatus::of(item, missing);
    let when = match item.last_checked_at {
        Some(then) => ago(then, now),
        None => "not checked".into(),
    };
    format!("{} · {when}", status.detail(item))
}

pub fn section_name(section: &CourseSection) -> String {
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
    pub live: HashMap<String, Vec<CourseSection>>,
    pub errors: Vec<String>,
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
                live.insert(
                    term.to_owned(),
                    sections_with_live_seats(sections, &pairs, &seats),
                );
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
    apply(items, items, live, checked_at, &mut HashSet::new())
}

/// Apply a background check to watches still present and unchanged since dispatch.
/// Keep current notification preferences and missing flags for unchecked watches.
pub fn apply(
    items: &[WatchItem],
    requested: &[WatchItem],
    live: &HashMap<String, Vec<CourseSection>>,
    checked_at: f64,
    missing_watch: &mut HashSet<String>,
) -> Outcome {
    let mut next = Vec::new();
    let mut alerts = Vec::new();
    let mut missing = Vec::new();
    let mut checked_term_codes: Vec<String> = live.keys().cloned().collect();
    checked_term_codes.sort();
    for item in items {
        let Some(sections) = live.get(&item.term_code) else {
            next.push(item.clone());
            continue;
        };
        if !requested.iter().any(|w| {
            w.term_code == item.term_code
                && w.crn == item.crn
                && w.course_key == item.course_key
                && w.added_at == item.added_at
                && w.last_checked_at == item.last_checked_at
        }) {
            next.push(item.clone());
            continue;
        }
        missing_watch.remove(&item.id());
        let found = sections.iter().find(|s| s.crn == item.crn);
        let Some(section) = found else {
            let mut kept = item.clone();
            kept.last_checked_at = Some(checked_at);
            missing_watch.insert(kept.id());
            missing.push(kept.id());
            next.push(kept);
            continue;
        };
        let seats = section.open_seats();
        let wait = section.waitlist_remaining;
        let seat_alert = item.last_seats_remaining <= 0 && seats > 0;
        let wait_alert = item.notify_on_waitlist
            && !seat_alert
            && seats <= 0
            && item.last_waitlist_remaining <= 0
            && wait > 0;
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
                waitlist_remaining: wait,
            });
        }
        let mut updated = item.clone();
        updated.last_seats_remaining = seats;
        updated.last_waitlist_remaining = wait;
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
            seat_capacity: capacity,
            last_checked_at: checked,
            notify_on_waitlist: false,
            last_notified_at: None,
        }
    }

    #[test]
    fn row_line_uses_the_last_check_not_an_older_snapshot() {
        assert_eq!(
            row_line(&item(4, 42, Some(1_000.0)), false, 1_030.0),
            "4 of 42 open · just now"
        );
        assert_eq!(
            row_line(&item(0, 40, None), false, 1_000.0),
            "Full · not checked"
        );
        assert_eq!(
            row_line(&item(4, 42, Some(1_000.0)), true, 90_000.0),
            "No longer listed · yesterday"
        );
    }

    fn live_seat(queued: i32) -> LiveSeat {
        LiveSeat {
            crn: "12726".into(),
            seats_remaining: 2,
            seat_capacity: 42,
            waitlist_count: queued,
            waitlist_capacity: 10,
            waitlist_remaining: 10 - queued,
        }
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
            let outcome = compare(&items, &result.live, time);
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
    fn partial_check_keeps_missing_status_and_isolates_reused_crns() {
        let first = item(0, 42, Some(1.0));
        let mut second = first.clone();
        second.term_code = "202730".into();
        second.section_label = "09".into();
        let mut missing = HashSet::from([first.id(), second.id()]);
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
        let outcome = apply(&items, &items, &result.live, 2., &mut missing);
        assert_eq!(outcome.checked_term_codes, ["202730"]);
        assert_eq!(outcome.items[0], first);
        assert_eq!(missing, HashSet::from([first.id()]));
        assert_eq!(outcome.alerts.len(), 1);
        assert_eq!(outcome.alerts[0].term_code, second.term_code);
        assert_eq!(outcome.alerts[0].section_name, "Section 09");
        let recovered = fetch(&items, "", &[], |_, _| Ok(vec![live_seat(0)]));
        let again = apply(
            &outcome.items,
            &outcome.items,
            &recovered.live,
            3.,
            &mut missing,
        );
        assert!(missing.is_empty());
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
        let mut missing = HashSet::new();
        let outcome = apply(&current, &requested, &live, 3., &mut missing);
        assert_eq!(outcome.items, current);
        assert!(missing.is_empty());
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
