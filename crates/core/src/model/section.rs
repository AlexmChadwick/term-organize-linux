use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CourseKey {
    pub subject: String,
    pub number: String,
}

impl CourseKey {
    pub fn parse(raw: &str) -> Option<Self> {
        let cleaned = raw.to_ascii_uppercase().replace('-', " ");
        let letters: String = cleaned
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        let rest = cleaned[letters.len()..].trim();
        if letters.is_empty() || rest.is_empty() || !rest.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return None;
        }
        Some(Self {
            subject: letters,
            number: rest.to_string(),
        })
    }

    pub fn level(&self) -> Option<i32> {
        self.number
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .map(|d| d as i32)
    }

    pub fn numeric_value(&self) -> i32 {
        numeric_course_number(&self.number)
    }
}

pub(crate) fn numeric_course_number(number: &str) -> i32 {
    let end = number
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(number.len());
    number[..end].parse().unwrap_or(0)
}

pub(crate) fn compare_course_codes(a: (&str, &str), b: (&str, &str)) -> std::cmp::Ordering {
    a.0.cmp(b.0)
        .then_with(|| numeric_course_number(a.1).cmp(&numeric_course_number(b.1)))
        .then_with(|| a.1.cmp(b.1))
}

impl fmt::Display for CourseKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.subject, self.number)
    }
}

impl PartialOrd for CourseKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CourseKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        compare_course_codes(
            (&self.subject, &self.number),
            (&other.subject, &other.number),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct DaySet(pub u8);

impl DaySet {
    pub const SUNDAY: Self = Self(1 << 0);
    pub const MONDAY: Self = Self(1 << 1);
    pub const TUESDAY: Self = Self(1 << 2);
    pub const WEDNESDAY: Self = Self(1 << 3);
    pub const THURSDAY: Self = Self(1 << 4);
    pub const FRIDAY: Self = Self(1 << 5);
    pub const SATURDAY: Self = Self(1 << 6);
    pub const WEEKDAYS: Self = Self(0b0111110);
    pub const LETTERS: [&str; 7] = ["U", "M", "T", "W", "R", "F", "S"];
    pub const SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    pub const FULL: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];

    pub fn new(raw: u8) -> Self {
        Self(raw & 0x7f)
    }
    pub fn from_indices(indices: impl IntoIterator<Item = i32>) -> Self {
        let mut raw = 0u8;
        for i in indices {
            if (0..=6).contains(&i) {
                raw |= 1 << i;
            }
        }
        Self(raw)
    }
    pub fn contains_day(self, index: i32) -> bool {
        (0..=6).contains(&index) && self.0 & (1 << index) != 0
    }
    pub fn indices(self) -> Vec<i32> {
        (0..=6).filter(|&i| self.contains_day(i)).collect()
    }
    pub fn count(self) -> u32 {
        self.0.count_ones()
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
    pub fn is_disjoint(self, other: Self) -> bool {
        self.0 & other.0 == 0
    }
    pub fn is_subset(self, other: Self) -> bool {
        self.0 & other.0 == self.0
    }
    pub fn compact_label(self) -> String {
        self.indices()
            .into_iter()
            .map(|i| Self::LETTERS[i as usize])
            .collect()
    }
    pub fn short_label(self) -> String {
        self.indices()
            .into_iter()
            .map(|i| Self::SHORT[i as usize].to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn insert(&mut self, day: Self) {
        self.0 |= day.0;
    }
    pub fn remove(&mut self, day: Self) {
        self.0 &= !day.0;
    }
    pub fn contains(self, day: Self) -> bool {
        self.0 & day.0 == day.0 && day.0 != 0
    }
}

impl Serialize for DaySet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0 & 0x7f)
    }
}
impl<'de> Deserialize<'de> for DaySet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(u8::deserialize(deserializer)? & 0x7f))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    #[serde(default)]
    pub days: DaySet,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campus_code: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
}

impl Meeting {
    pub fn is_final_exam(&self) -> bool {
        self.kind.to_ascii_lowercase().contains("final")
    }
    pub fn has_time(&self) -> bool {
        self.start.is_some() && self.end.is_some() && !self.days.is_empty()
    }
    pub fn time_label(&self) -> String {
        match (self.start, self.end) {
            (Some(s), Some(e)) => range_label(s, e),
            _ => "Time TBA".into(),
        }
    }
    pub fn location_label(&self) -> String {
        let b = self.building_code.as_deref().or(self.building.as_deref());
        match (b, self.room.as_deref()) {
            (Some(b), Some(r)) => format!("{b} {r}"),
            (Some(b), None) => b.to_string(),
            _ => "Location TBA".into(),
        }
    }
    pub fn long_location_label(&self) -> String {
        let b = self.building.as_deref().or(self.building_code.as_deref());
        match (b, self.room.as_deref()) {
            (Some(b), Some(r)) => format!("{b} {r}"),
            (Some(b), None) => b.to_string(),
            _ => "Location TBA".into(),
        }
    }
    pub fn is_online(&self) -> bool {
        let b = format!(
            "{}{}",
            self.building.as_deref().unwrap_or(""),
            self.building_code.as_deref().unwrap_or("")
        );
        b.to_ascii_lowercase().contains("online") || self.campus_code.as_deref() == Some("VTL")
    }
    pub fn overlaps(&self, other: &Meeting) -> bool {
        let (Some(start), Some(end), Some(os), Some(oe)) =
            (self.start, self.end, other.start, other.end)
        else {
            return false;
        };
        if self.days.intersection(other.days).is_empty() || !(start < oe && os < end) {
            return false;
        }
        date_windows_overlap(
            self.start_date.as_deref(),
            self.end_date.as_deref(),
            other.start_date.as_deref(),
            other.end_date.as_deref(),
        )
    }
}

pub fn date_windows_overlap(
    a_start: Option<&str>,
    a_end: Option<&str>,
    b_start: Option<&str>,
    b_end: Option<&str>,
) -> bool {
    let as_ = a_start.unwrap_or("0000-00-00");
    let ae = a_end.unwrap_or("9999-99-99");
    let bs = b_start.unwrap_or("0000-00-00");
    let be = b_end.unwrap_or("9999-99-99");
    as_ <= be && bs <= ae
}

pub fn label_minutes(minutes: i32, include_period: bool) -> String {
    let h24 = minutes.div_euclid(60).rem_euclid(24);
    let m = minutes.rem_euclid(60);
    let h12 = if h24 % 12 == 0 { 12 } else { h24 % 12 };
    let period = if h24 < 12 { "AM" } else { "PM" };
    let base = format!("{h12}:{m:02}");
    if include_period {
        format!("{base} {period}")
    } else {
        base
    }
}

pub fn range_label(start: i32, end: i32) -> String {
    let same = (start / 60 < 12) == (end / 60 < 12);
    format!(
        "{} - {}",
        label_minutes(start, !same),
        label_minutes(end, true)
    )
}

pub fn hour_axis_label(hour: i32) -> String {
    let h12 = if hour % 12 == 0 { 12 } else { hour % 12 };
    let suffix = if hour < 12 || hour == 24 { "a" } else { "p" };
    format!("{h12}{suffix}")
}

/// `8 AM`, `12 PM`, `9 PM`. 24 is the midnight that ends the day (`SettingsFormat.hourLabel`).
pub fn hour_label(hour: i32) -> String {
    let hour24 = hour.rem_euclid(24);
    let hour12 = if hour24 % 12 == 0 { 12 } else { hour24 % 12 };
    let period = if hour24 < 12 { "AM" } else { "PM" };
    format!("{hour12} {period}")
}

pub fn minutes_from_hhmm(value: i32) -> i32 {
    (value / 100) * 60 + value % 100
}

/// Seat text for a section row: `3 of 15 open` (`3 seats` when the capacity is
/// unknown), prefixed `Full · ` at 0 seats and followed by `Waitlist 7/10` when
/// the section has a waitlist capacity. A queue without a capacity reads
/// `Waitlist 2`. Seats held by a queue read `0 of 15 open · Waitlist 3/10`, so
/// the word appears once.
pub fn seat_wait_label(section: &CourseSection) -> String {
    let seats = section.open_seats();
    let mut parts = Vec::new();
    if section.seats_remaining <= 0 {
        parts.push("Full".to_string());
    }
    parts.push(if section.seat_capacity > 0 {
        format!("{seats} of {} open", section.seat_capacity)
    } else if seats == 1 {
        "1 seat".to_string()
    } else {
        format!("{seats} seats")
    });
    if section.waitlist_capacity > 0 {
        parts.push(format!(
            "Waitlist {}/{}",
            section.waitlist_count, section.waitlist_capacity
        ));
    } else if section.waitlist_count > 0 {
        parts.push(format!("Waitlist {}", section.waitlist_count));
    }
    parts.join(" · ")
}

/// What a section shows for its seats: the text and the style class to draw it
/// in (`warning` for a section whose seats a queue holds).
pub fn seat_display(section: &CourseSection) -> (String, Option<&'static str>) {
    (seat_wait_label(section), seat_style_class(section))
}

/// `warning` (orange) when seats exist but a waitlist holds them, else none.
pub fn seat_style_class(section: &CourseSection) -> Option<&'static str> {
    section.is_waitlisted().then_some("warning")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instructor {
    pub name: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

impl Instructor {
    pub fn display_name(&self) -> String {
        display_name(&self.name)
    }
}

pub fn display_name(raw: &str) -> String {
    if let Some((last, first)) = raw
        .split_once(',')
        .filter(|(_, first)| !first.trim().is_empty())
    {
        format!("{} {}", first.trim(), last.trim())
    } else {
        raw.trim().to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseSection {
    pub crn: String,
    pub subject: String,
    pub number: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub section_number: String,
    #[serde(default)]
    pub part_of_term: String,
    #[serde(default)]
    pub seat_capacity: i32,
    #[serde(default)]
    pub seats_remaining: i32,
    #[serde(default)]
    pub enrollment: i32,
    #[serde(default)]
    pub waitlist_capacity: i32,
    #[serde(default)]
    pub waitlist_count: i32,
    #[serde(default)]
    pub waitlist_remaining: i32,
    #[serde(default)]
    pub class_type: String,
    #[serde(default)]
    pub honors: bool,
    #[serde(default)]
    pub campus: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_method: Option<String>,
    #[serde(default)]
    pub meetings: Vec<Meeting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructors: Option<Vec<Instructor>>,
    #[serde(default)]
    pub cross_list_crns: Vec<String>,
    #[serde(default)]
    pub attributes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prereqs: Option<super::requisite::Requisite>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coreqs: Option<super::requisite::Requisite>,
    /// Banner `creditHours` for this section. A default, not the high value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_hours: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_hour_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_hour_high: Option<f64>,
    /// Parsed enrollment restrictions. Absent until the lazy details load stores them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restrictions: Option<Vec<super::restriction::EnrollmentRestriction>>,
}

impl CourseSection {
    /// `None` until restrictions have been loaded. `Some(true)` when the section is CPS-only.
    pub fn cps_only(&self) -> Option<bool> {
        self.restrictions
            .as_ref()
            .map(|restrictions| super::restriction::is_cps_only(restrictions))
    }

    pub fn course_key(&self) -> CourseKey {
        CourseKey {
            subject: self.subject.clone(),
            number: self.number.clone(),
        }
    }
    /// Freed seats go to the waitlist first, so a section with a queue is not open.
    pub fn is_open(&self) -> bool {
        self.open_seats() > 0
    }
    /// Seats a student could take now: none while anyone is queued.
    pub fn open_seats(&self) -> i32 {
        if self.waitlist_count > 0 {
            0
        } else {
            self.seats_remaining.max(0)
        }
    }
    /// Seats exist but a queue holds them.
    pub fn is_waitlisted(&self) -> bool {
        self.seats_remaining > 0 && self.waitlist_count > 0
    }
    pub fn is_full(&self) -> bool {
        !self.is_open()
    }
    pub fn is_online(&self) -> bool {
        self.campus.to_ascii_lowercase().contains("online")
            || self
                .instruction_method
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("online")
    }
    pub fn weekly_meetings(&self) -> Vec<&Meeting> {
        self.iter_weekly_meetings().collect()
    }
    pub(crate) fn iter_weekly_meetings(&self) -> impl Iterator<Item = &Meeting> {
        self.meetings
            .iter()
            .filter(|m| m.has_time() && !m.is_final_exam())
    }
    pub fn final_exam(&self) -> Option<&Meeting> {
        self.meetings.iter().find(|m| m.is_final_exam())
    }
    pub fn meeting_days(&self) -> DaySet {
        self.iter_weekly_meetings()
            .fold(DaySet(0), |a, m| a.union(m.days))
    }
    pub fn instructor_label(&self) -> String {
        let Some(instructors) = &self.instructors else {
            return "Instructor unavailable".into();
        };
        if instructors.is_empty() {
            return "TBA".into();
        }
        let mut list = instructors.clone();
        list.sort_by_key(|instructor| std::cmp::Reverse(instructor.primary));
        list.iter()
            .map(|i| i.display_name())
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn schedule_summary(&self) -> String {
        let weekly = self.weekly_meetings();
        if weekly.is_empty() {
            return if self.is_online() {
                "Asynchronous / online".into()
            } else {
                "Times TBA".into()
            };
        }
        weekly
            .iter()
            .map(|m| format!("{} {}", m.days.compact_label(), m.time_label()))
            .collect::<Vec<_>>()
            .join(" · ")
    }
    pub fn seats_label(&self) -> String {
        format!("{} of {} seats", self.open_seats(), self.seat_capacity)
    }
    pub fn conflicts_with(&self, other: &CourseSection) -> bool {
        let mine: Vec<&Meeting> = self.weekly_meetings();
        let theirs: Vec<&Meeting> = other.weekly_meetings();
        mine.iter().any(|a| theirs.iter().any(|b| a.overlaps(b)))
    }
    pub fn has_no_campus(&self) -> bool {
        self.campus.to_ascii_lowercase().contains("no campus")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(seats: i32, wait_capacity: i32, wait_count: i32) -> CourseSection {
        serde_json::from_value(serde_json::json!({
            "crn": "39766", "subject": "INAM", "number": "1925",
            "seatCapacity": 15, "seatsRemaining": seats,
            "waitlistCapacity": wait_capacity, "waitlistCount": wait_count,
            "waitlistRemaining": wait_capacity - wait_count,
        }))
        .unwrap()
    }

    #[test]
    fn missing_wait_fields_decode_as_zero() {
        let s: CourseSection =
            serde_json::from_str(r#"{"crn":"1","subject":"CS","number":"1"}"#).unwrap();
        assert_eq!((s.waitlist_capacity, s.waitlist_count), (0, 0));
    }

    #[test]
    fn no_waitlist_keeps_the_existing_label() {
        let s = section(1, 0, 0);
        assert!(s.is_open() && !s.is_waitlisted());
        assert_eq!(seat_wait_label(&s), "1 of 15 open");
        assert!(!section(0, 0, 0).is_open());
    }

    #[test]
    fn full_section_with_waitlist_shows_count_over_capacity() {
        let s = section(0, 10, 7);
        assert!(!s.is_open() && s.is_full() && !s.is_waitlisted());
        assert_eq!(seat_wait_label(&s), "Full · 0 of 15 open · Waitlist 7/10");
    }

    #[test]
    fn seats_with_a_queue_are_not_open() {
        let s = section(3, 10, 2);
        assert!(!s.is_open() && s.is_waitlisted());
        assert_eq!(seat_wait_label(&s), "0 of 15 open · Waitlist 2/10");
        let stats = crate::search::make_stats(&[s]);
        assert_eq!((stats.open_section_count, stats.seats_remaining), (0, 0));
    }

    #[test]
    fn open_seats_is_zero_behind_a_queue_and_drives_full_and_text() {
        let queued = section(3, 10, 2);
        assert_eq!((queued.open_seats(), queued.is_full()), (0, true));
        assert_eq!(queued.seats_label(), "0 of 15 seats");
        assert_eq!(section(3, 10, 0).open_seats(), 3);
        assert!(!section(3, 10, 0).is_full());
    }

    #[test]
    fn mixed_sections_count_open_seats_separately_from_waitlist_space() {
        let mut sections = [
            section(4, 10, 1),
            section(2, 0, 0),
            section(-1, 0, 0),
            section(0, 5, 5),
        ];
        let stats = crate::search::make_stats(&sections);
        assert_eq!((stats.open_section_count, stats.seats_remaining), (1, 2));
        assert_eq!(stats.waitlist_open_count, 1);

        // The last person leaves the queue without a change in raw seats.
        sections[0] = section(4, 10, 0);
        let stats = crate::search::make_stats(&sections);
        assert_eq!((stats.open_section_count, stats.seats_remaining), (2, 6));
        assert_eq!(stats.waitlist_open_count, 1);
    }

    #[test]
    fn row_text_names_waitlist_once_and_styles_only_queued_sections() {
        assert_eq!(
            seat_display(&section(0, 10, 7)),
            ("Full · 0 of 15 open · Waitlist 7/10".to_string(), None)
        );
        let (text, class) = seat_display(&section(3, 10, 2));
        assert_eq!(text, "0 of 15 open · Waitlist 2/10");
        assert!(class == Some("warning") && text.matches("Waitlist").count() == 1);
        assert_eq!(
            seat_display(&section(3, 0, 0)),
            ("3 of 15 open".to_string(), None)
        );
        let (text, class) = seat_display(&section(3, 0, 2));
        assert_eq!(text, "0 of 15 open · Waitlist 2");
        assert_eq!(class, Some("warning"));
    }

    #[test]
    fn row_text_has_no_lowercase_waitlist_leftover() {
        for s in [section(1, 0, 0), section(0, 0, 0), section(3, 10, 0)] {
            assert!(!seat_wait_label(&s).contains("waitlist 0"));
        }
        assert_eq!(seat_wait_label(&section(0, 0, 0)), "Full · 0 of 15 open");
        let mut unknown = section(1, 0, 0);
        unknown.seat_capacity = 0;
        assert_eq!(seat_wait_label(&unknown), "1 seat");
        unknown.seats_remaining = 4;
        assert_eq!(seat_wait_label(&unknown), "4 seats");
    }

    #[test]
    fn style_class_is_warning_only_when_a_queue_holds_seats() {
        assert_eq!(seat_style_class(&section(3, 10, 2)), Some("warning"));
        assert_eq!(seat_style_class(&section(3, 0, 2)), Some("warning"));
        assert_eq!(seat_style_class(&section(0, 10, 7)), None);
        assert_eq!(seat_style_class(&section(3, 10, 0)), None);
    }

    #[test]
    fn empty_queue_with_seats_is_open() {
        let s = section(3, 10, 0);
        assert!(s.is_open() && !s.is_waitlisted());
        assert_eq!(crate::search::make_stats(&[s]).open_section_count, 1);
    }
}
