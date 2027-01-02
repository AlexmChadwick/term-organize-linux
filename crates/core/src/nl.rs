//! Deterministic English parsing for schedule preferences. The draft, grounding cues
//! and clock conversion follow ScheduleAssistant.swift. Extraction and language
//! detection use local heuristics and can differ from the on-device model.

use crate::model::*;
use icu_normalizer::ComposingNormalizerBorrowed;
use regex::{Captures, Regex};
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftWeekday {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}

impl DraftWeekday {
    pub fn day(self) -> DaySet {
        match self {
            Self::Sunday => DaySet::SUNDAY,
            Self::Monday => DaySet::MONDAY,
            Self::Tuesday => DaySet::TUESDAY,
            Self::Wednesday => DaySet::WEDNESDAY,
            Self::Thursday => DaySet::THURSDAY,
            Self::Friday => DaySet::FRIDAY,
            Self::Saturday => DaySet::SATURDAY,
        }
    }
    pub fn parse(word: &str) -> Option<Self> {
        let w = word.to_ascii_lowercase();
        Some(match w.as_str() {
            "sunday" | "sun" | "sundays" => Self::Sunday,
            "monday" | "mon" | "mondays" => Self::Monday,
            "tuesday" | "tue" | "tues" | "tuesdays" => Self::Tuesday,
            "wednesday" | "wed" | "wednesdays" => Self::Wednesday,
            "thursday" | "thu" | "thur" | "thurs" | "thursdays" => Self::Thursday,
            "friday" | "fri" | "fridays" => Self::Friday,
            "saturday" | "sat" | "saturdays" => Self::Saturday,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftTime {
    EarlyMorning,
    Morning,
    Midday,
    Afternoon,
    Evening,
    Night,
}

impl DraftTime {
    fn band(self) -> TimeBand {
        match self {
            Self::EarlyMorning => TimeBand::EarlyMorning,
            Self::Morning => TimeBand::Morning,
            Self::Midday => TimeBand::Midday,
            Self::Afternoon => TimeBand::Afternoon,
            Self::Evening => TimeBand::Evening,
            Self::Night => TimeBand::Night,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftLayout {
    FewerDays,
    SpreadOut,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftBreaks {
    AvoidBackToBack,
    TimeToWalk,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftFormat {
    InPerson,
    Online,
    Hybrid,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftSeats {
    OpenSeatsOnly,
    WaitlistOk,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftBlock {
    pub label: String,
    pub days: Vec<DraftWeekday>,
    pub start: String,
    pub end: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreferencesDraft {
    pub preferred_times: Option<Vec<DraftTime>>,
    pub avoided_times: Option<Vec<DraftTime>>,
    pub earliest_start: Option<String>,
    pub latest_end: Option<String>,
    pub time_limits_flexible: Option<bool>,
    pub days_off: Option<Vec<DraftWeekday>>,
    pub days_off_required: Option<bool>,
    pub layout: Option<DraftLayout>,
    pub max_classes_per_day: Option<i32>,
    pub max_hours_per_day: Option<i32>,
    pub breaks: Option<DraftBreaks>,
    pub wants_lunch: Option<bool>,
    pub blocked_times: Option<Vec<DraftBlock>>,
    pub format: Option<DraftFormat>,
    pub seats: Option<DraftSeats>,
}

impl PreferencesDraft {
    pub const MAX_BLOCKS: usize = 8;
    pub fn is_empty(&self) -> bool {
        self.preferred_times
            .as_ref()
            .map(|v| v.is_empty())
            .unwrap_or(true)
            && self
                .avoided_times
                .as_ref()
                .map(|v| v.is_empty())
                .unwrap_or(true)
            && self.earliest_start.is_none()
            && self.latest_end.is_none()
            && self.days_off.as_ref().map(|v| v.is_empty()).unwrap_or(true)
            && self.layout.is_none()
            && self.max_classes_per_day.is_none()
            && self.max_hours_per_day.is_none()
            && self.breaks.is_none()
            && self.wants_lunch != Some(true)
            && self
                .blocked_times
                .as_ref()
                .map(|v| v.is_empty())
                .unwrap_or(true)
            && self.format.is_none()
            && self.seats.is_none()
    }
    pub fn filled_count(&self) -> i32 {
        let mut n = 0;
        if self.preferred_times.as_ref().is_some_and(|v| !v.is_empty()) {
            n += 1;
        }
        if self.avoided_times.as_ref().is_some_and(|v| !v.is_empty()) {
            n += 1;
        }
        if self.earliest_start.is_some() {
            n += 1;
        }
        if self.latest_end.is_some() {
            n += 1;
        }
        if self.days_off.as_ref().is_some_and(|v| !v.is_empty()) {
            n += 1;
        }
        if self.layout.is_some() {
            n += 1;
        }
        if self.max_classes_per_day.is_some() || self.max_hours_per_day.is_some() {
            n += 1;
        }
        if self.breaks.is_some() {
            n += 1;
        }
        if self.wants_lunch == Some(true) {
            n += 1;
        }
        n += self.blocked_times.as_ref().map(|v| v.len()).unwrap_or(0) as i32;
        if self.format.is_some() {
            n += 1;
        }
        if self.seats.is_some() {
            n += 1;
        }
        n
    }
    pub fn applied(&self, base: &SchedulePreferences) -> SchedulePreferences {
        let mut p = base.clone();
        for time in self.preferred_times.as_deref().unwrap_or(&[]) {
            p.set_band(time.band(), TimePreference::Prefer);
        }
        for time in self.avoided_times.as_deref().unwrap_or(&[]) {
            p.set_band(time.band(), TimePreference::Avoid);
        }
        let strength = if self.time_limits_flexible == Some(true) {
            PreferenceStrength::Preferred
        } else {
            PreferenceStrength::Required
        };
        if let Some(minutes) = self.earliest_start.as_deref().and_then(minutes_from_clock) {
            if minutes < 24 * 60 {
                p.earliest_start = Some(TimeLimit { minutes, strength });
            }
        }
        if let Some(minutes) = self.latest_end.as_deref().and_then(minutes_from_clock) {
            if minutes > p.earliest_start.as_ref().map(|l| l.minutes).unwrap_or(0) {
                p.latest_end = Some(TimeLimit { minutes, strength });
            }
        }
        if let Some(wanted) = &self.days_off {
            if !wanted.is_empty() {
                p.days_off = wanted.iter().fold(DaySet(0), |a, d| a.union(d.day()));
                p.days_off_strength = if self.days_off_required == Some(true) {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
            }
        }
        match self.layout {
            Some(DraftLayout::FewerDays) => p.day_layout = DayLayout::FewerDays,
            Some(DraftLayout::SpreadOut) => p.day_layout = DayLayout::SpreadOut,
            None => {}
        }
        if let Some(count) = self.max_classes_per_day {
            if (1..=8).contains(&count) {
                p.max_classes_per_day = Some(count);
            }
        }
        if let Some(hours) = self.max_hours_per_day {
            if (1..=12).contains(&hours) {
                p.max_minutes_per_day = Some(hours * 60);
            }
        }
        match self.breaks {
            Some(DraftBreaks::AvoidBackToBack) => p.breaks = BreakPreference::AvoidBackToBack,
            Some(DraftBreaks::TimeToWalk) => {
                p.breaks = BreakPreference::AtLeast;
                p.minimum_break_minutes = 15;
                p.minimum_break_strength = PreferenceStrength::Preferred;
            }
            None => {}
        }
        if self.wants_lunch == Some(true) && p.lunch.is_none() {
            p.lunch = Some(LunchBreak::default());
        }
        for block in self
            .blocked_times
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .take(Self::MAX_BLOCKS)
        {
            let Some(start) = minutes_from_clock(&block.start) else {
                continue;
            };
            let Some(mut end) = minutes_from_clock(&block.end) else {
                continue;
            };
            // Swift repairs ambiguous draft ends. Typed ranges have already
            // passed the stricter ordering check in block_range.
            if end <= start && end < 12 * 60 {
                end += 12 * 60;
            }
            let days = block.days.iter().fold(DaySet(0), |a, d| a.union(d.day()));
            let candidate = BlockedTime {
                id: Uuid::new_v4(),
                label: block.label.clone(),
                days,
                start,
                end,
                strength: PreferenceStrength::Required,
                is_enabled: true,
            };
            if !candidate.is_valid() {
                continue;
            }
            let label = label_key(&candidate.label);
            let dup = p.blocked_times.iter().any(|b| {
                b.days == candidate.days
                    && b.start == candidate.start
                    && b.end == candidate.end
                    && label_key(&b.label) == label
            });
            if !dup {
                p.blocked_times.push(candidate);
            }
        }
        match self.format {
            Some(DraftFormat::InPerson) => p.format = FormatPreference::InPerson,
            Some(DraftFormat::Online) => p.format = FormatPreference::Online,
            Some(DraftFormat::Hybrid) => p.format = FormatPreference::Hybrid,
            None => {}
        }
        match self.seats {
            Some(DraftSeats::OpenSeatsOnly) => p.seats = SeatPolicy::OpenOnly,
            Some(DraftSeats::WaitlistOk) => p.seats = SeatPolicy::WaitlistOk,
            None => {}
        }
        p.normalized()
    }
    pub fn grounded(&self, description: &str) -> Self {
        if !is_english(description) {
            return self.clone();
        }
        self.grounded_in_english(description)
    }
    fn grounded_in_english(&self, description: &str) -> Self {
        let text = format!(" {} ", description.to_ascii_lowercase());
        let mentions = |cues: &[&str]| cues.iter().any(|c| text.contains(c));
        let mut copy = self.clone();
        if !mentions(&[
            "online",
            "remote",
            "virtual",
            "zoom",
            "in person",
            "in-person",
            "on campus",
            "on-campus",
            "hybrid",
            "face to face",
            "face-to-face",
        ]) {
            copy.format = None;
        }
        if !mentions(&[
            "seat",
            "waitlist",
            "wait list",
            "wait-list",
            "capacity",
            "full class",
            "full section",
            "open section",
            "open class",
            "closed class",
        ]) {
            copy.seats = None;
        }
        if !mentions(&[
            "back to back",
            "back-to-back",
            "walk",
            "between class",
            "between building",
            "break between",
            "gap",
            "rush",
            "far apart",
            "time to get",
            "travel",
        ]) {
            copy.breaks = None;
        }
        if !mentions(&["lunch", "meal", " eat "]) {
            copy.wants_lunch = None;
        }
        if !mentions(&[
            "few days",
            "fewer days",
            "fewest days",
            "spread",
            "evenly",
            "compact",
            "long weekend",
            "bunch",
            "pack ",
            "cram",
            "consolidat",
            "every day",
            "each day",
            "all week",
            "days a week",
            "days per week",
            "days on campus",
        ]) {
            copy.layout = None;
        }
        let per_day = mentions(&[
            "per day",
            "a day",
            "each day",
            "every day",
            "in a day",
            "in one day",
            "daily",
            "same day",
        ]) && has_quantity(&text);
        if !(per_day && text.contains("class")) {
            copy.max_classes_per_day = None;
        }
        if !(per_day && text.contains("hour")) {
            copy.max_hours_per_day = None;
        }
        let clauses = clauses_of(&text);
        let has = |cues: &[&str], clause: &str| cues.iter().any(|c| clause.contains(c));
        let time_limit = [
            "before",
            "after",
            "earlier than",
            "later than",
            "start",
            "finish",
            "end by",
            "done by",
            "out by",
            "no classes",
            "nothing",
        ];
        let weekday = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
        let off = [
            " off",
            "free",
            "no class",
            "without class",
            "skip",
            "nothing on",
        ];
        let no_classes = ["no class on", "no classes on", "nothing on"];
        let firm = [
            "must",
            "have to",
            "has to",
            "need to",
            "i need",
            "can't",
            "can’t",
            "cannot",
            "can not",
            "no way",
            "never",
            "always",
            "required",
            "i work",
            "my job",
            "my shift",
            "shifts",
            "only available",
        ];
        // Swift lists only the punctuated spellings. Compare whole words so
        // "vacant" does not read as firm.
        let is_firm = |clause: &str| {
            has(&firm, clause)
                || clause
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| word == "cant")
        };
        let soft = [
            "ideally",
            "prefer",
            "if possible",
            "if i can",
            "if it's possible",
            "would like",
            "i'd like",
            "i’d like",
            "id like",
            "rather",
            "hopefully",
            "try to",
            "nice if",
            "would be nice",
            "wish",
        ];
        let limit_clauses: Vec<_> = clauses
            .iter()
            .filter(|c| has(&time_limit, c))
            .cloned()
            .collect();
        copy.time_limits_flexible = Some(
            !limit_clauses.is_empty() && limit_clauses.iter().all(|c| has(&soft, c) && !is_firm(c)),
        );
        let off_clauses: Vec<_> = clauses
            .iter()
            .filter(|c| has(&weekday, c) && has(&off, c))
            .cloned()
            .collect();
        copy.days_off_required = Some(
            off_clauses
                .iter()
                .any(|c| is_firm(c) || has(&no_classes, c)),
        );
        copy
    }
}

fn label_key(label: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&label.trim().to_lowercase())
        .into_owned()
}

const NUMBERS: [&str; 12] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve",
];

fn has_quantity(text: &str) -> bool {
    // ScheduleAssistant's English grounding vocabulary omits "eleven".
    // Extraction can still read it when a cue like "at most" grounds the cap.
    text.chars().any(char::is_numeric)
        || NUMBERS
            .into_iter()
            .filter(|word| *word != "eleven")
            .chain(["couple", "no more than", "at most", "max"])
            .any(|word| text.contains(word))
}

fn clauses_of(text: &str) -> Vec<String> {
    let mut parts = vec![text.to_string()];
    for sep in [",", ";", ".", "\n", " and ", " but "] {
        parts = parts
            .into_iter()
            .flat_map(|p| p.split(sep).map(|s| s.to_string()).collect::<Vec<_>>())
            .collect();
    }
    parts
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn is_english(text: &str) -> bool {
    let letters: String = text
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || c.is_whitespace())
        .collect();
    let words: Vec<&str> = letters.split_whitespace().collect();
    if words.is_empty() {
        return false;
    }
    let english = [
        "the", "a", "i", "my", "no", "classes", "class", "before", "after", "off", "and", "have",
        "on", "with", "friday", "fridays", "monday", "like", "lunch", "work",
    ];
    let hits = words
        .iter()
        .filter(|w| english.contains(&w.to_ascii_lowercase().as_str()))
        .count();
    hits * 5 >= words.len() || hits >= 3
}

pub fn minutes_from_clock(text: &str) -> Option<i32> {
    let mut s: String = text
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect();
    match s.as_str() {
        "noon" => return Some(12 * 60),
        "midnight" => return Some(24 * 60),
        _ => {}
    }
    let mut meridiem = None;
    if s.ends_with("am") {
        meridiem = Some(false);
        s.truncate(s.len() - 2);
    } else if s.ends_with("pm") {
        meridiem = Some(true);
        s.truncate(s.len() - 2);
    }
    if s.is_empty() {
        return None;
    }
    let (mut hour, minute) = if let Some((h, m)) = s.split_once(':') {
        (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?)
    } else if (3..=4).contains(&s.len()) {
        let number: i32 = s.parse().ok()?;
        (number / 100, number % 100)
    } else {
        (s.parse::<i32>().ok()?, 0)
    };
    if !(0..=24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    if let Some(is_pm) = meridiem {
        if !(1..=12).contains(&hour) {
            return None;
        }
        if is_pm && hour < 12 {
            hour += 12;
        }
        if !is_pm && hour == 12 {
            hour = 0;
        }
    }
    let total = hour * 60 + minute;
    if total <= 24 * 60 {
        Some(total)
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub enum InterpretError {
    Empty,
    TooLong,
    NothingFound,
}

impl InterpretError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Empty => "Describe the schedule you want first.",
            Self::TooLong => "That’s a lot to read at once. Try describing the most important things in a few sentences.",
            Self::NothingFound => "Couldn’t find any schedule wishes in that. Try mentioning times, days or commitments, like “no classes before 10” or “work Tuesdays 1-5”.",
        }
    }
}

pub const MAX_DESCRIPTION: usize = 1500;

/// Reads English (and a few set phrases) into the same draft the survey applies.
pub fn interpret(text: &str) -> Result<PreferencesDraft, InterpretError> {
    let description = text.trim();
    if description.is_empty() {
        return Err(InterpretError::Empty);
    }
    if description.graphemes(true).nth(MAX_DESCRIPTION).is_some() {
        return Err(InterpretError::TooLong);
    }
    let (wishes, blocks) = take_blocks(&weekday_clauses(description));
    let mut draft = extract(&wishes);
    // Judge the language from the whole description. The words left after
    // removing weekday limits and commitments can be too few to recognize.
    if is_english(description) || is_english(&wishes) {
        draft = draft.grounded_in_english(&wishes);
    }
    draft.blocked_times = (!blocks.is_empty()).then_some(blocks);
    if draft.is_empty() {
        return Err(InterpretError::NothingFound);
    }
    Ok(draft)
}

// Contractions are often typed without the apostrophe. List the known forms,
// since any word ending in "nt" would include "want".
const CONTRACTION: &str =
    r"(?:\w+n['’]t|(?:do|does|did|ca|wo|would|should|could|is|are|was|have|has|must)nt)";

// A denial can precede modifiers or the whole request ("don't ever
// prefer", "don't want a maximum"). It does not carry into a separate wish
// ("don't like mornings so I prefer nights", "not a morning person I prefer").
fn negated(prefix: &str) -> bool {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[,;.!?\n&]|\b(?:and|or|but|yet|so|because|since|while|though|although)\b")
            .unwrap()
    });
    // "No Fridays" excludes a day, so a bare "no" does not deny what follows.
    static DENIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:not|never|no (?:way|need|desire|max(?:imum)?|limit)|{CONTRACTION})\b"
        ))
        .unwrap()
    });
    static SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\w+)\s+i\b").unwrap());
    let clause = BREAK.split(prefix).last().unwrap_or_default();
    DENIAL.find_iter(clause).last().is_some_and(|denial| {
        // "Don't think I prefer" still denies the preference.
        SUBJECT
            .captures_iter(&clause[denial.start()..])
            .all(|m| matches!(&m[1], "think" | "believe" | "say" | "feel" | "that" | "way"))
    })
}

// "I don't want Mondays off" and "I don't have to keep Mondays free" do not
// ask for a free day. `before` is the text up to the weekday or to the words
// that free it.
fn free_day_denied(before: &str) -> bool {
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:keep|leave|want|need|prefer|like|have|take|get|make)\s+",
            r"(?:to\s+)?(?:be\s+)?(?:(?:my|all|any)\s+)?$",
        ))
        .unwrap()
    });
    // "Don't forget to keep Mondays free" still asks for it.
    static REMINDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:forget|fail)\s+to\b").unwrap());
    REQUEST.is_match(before) && negated(before) && !REMINDER.is_match(before)
}

fn daily_limits(text: &str, draft: &mut PreferencesDraft) {
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        // Take the entire token so a fraction or range cannot donate its last digit.
        Regex::new(concat!(
            r"(\S+)\s+(class(?:es)?|hours?)(?: of class(?:es)?)?\s+",
            r"(?:per day|a day|each day|every day|in a day|in one day|daily|on the same day)\b",
        ))
        .unwrap()
    });
    // Only read a standalone count or an explicit request for a maximum.
    // Unknown comparisons (including lower bounds) must not tighten the survey.
    static CAP_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:^|[,;.!?\n]|\b(?:and|but|want|prefer|like|at most|up to|only|",
            r"max(?:imum)?(?: of)?|limit(?: me)? to|",
            r"(?:no|not|(?:don['’]?t|do not) want) more than))\s*$",
        ))
        .unwrap()
    });
    // A punctuated qualifier must stand on its own. In "at most 3 classes
    // a day, minimum 4 hours daily" the minimum introduces a new quantity.
    static LOWER_BOUND: LazyLock<Regex> = LazyLock::new(|| {
        let qualifier = concat!(
            r"(?:\+|(?:min(?:imum)?|at (?:(?:the|an?) )?(?:(?:very|bare|absolute) )?(?:least|minimum)|",
            r"(?:as|is) (?:an?|the|my) (?:(?:bare|absolute) )?minimum|or (?:more|higher|greater|above)|and (?:up|above)|plus)\b)",
        );
        let separator = format!(r"(?:[,:;]|{DASH_CLASS})[ \t]*");
        // "3 classes a day, a minimum". Require punctuation on both sides, as
        // "a minimum of 4 hours" is a separate quantity.
        let standalone =
            format!(r"(?:{qualifier}|(?:an?|the|my) (?:(?:bare|absolute) )?min(?:imum)?\b)");
        let parenthetical = format!(r"(?:{separator})?\([ \t]*{standalone}[ \t]*\)");
        let trailing = format!(
            r"{separator}{standalone}[ \t]*(?:$|[,;.!?\n]|(?:and|but|please|if|because|so|for|to)\b)"
        );
        Regex::new(&format!(
            r"^[ \t]*(?:{qualifier}|{parenthetical}|{trailing})"
        ))
        .unwrap()
    });
    for m in LIMIT.captures_iter(text) {
        let limit = m.get(0).unwrap();
        let prefix = &text[..limit.start()];
        let suffix = &text[limit.end()..];
        // In "don't want more than", the denial itself expresses the cap.
        if !CAP_PREFIX.is_match(prefix)
            || (negated(prefix) && !prefix.trim_end().ends_with("more than"))
            || LOWER_BOUND.is_match(suffix)
        {
            continue;
        }
        let quantity = &m[1];
        let number = quantity.parse::<i32>().ok().or_else(|| {
            NUMBERS
                .into_iter()
                .position(|word| word == quantity)
                .map(|i| i as i32 + 1)
        });
        match number {
            Some(n @ 1..=8) if m[2].starts_with("class") => draft.max_classes_per_day = Some(n),
            Some(n @ 1..=12) if m[2].starts_with("hour") => draft.max_hours_per_day = Some(n),
            _ => {}
        }
    }
}

fn time_bands(text: &str, draft: &mut PreferencesDraft) {
    use DraftTime::*;
    static BAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:(?:(avoid|no|not a|dislike|(?:don['’]?t|do not) (?:want|like))",
            r"|(prefer|like|love|want))\s+)?",
            r"(early mornings?|morning person|mornings?|midday|afternoons?|evenings?|night owl|nights?)\b",
        ))
        .unwrap()
    });
    let mut phrases = BAND.captures_iter(text).peekable();
    while let Some(m) = phrases.next() {
        let phrase = m.get(0).unwrap();
        let mut end = phrase.end();
        let mut names = vec![&m[3]];
        // Read the whole list before assigning intent. A new cue, such as
        // "prefer" in "avoid nights and prefer mornings", starts a new list.
        while let Some(next) = phrases.peek() {
            let name = next.get(3).unwrap();
            let join = text[end..name.start()].trim();
            if !matches!(join, "and" | "or" | "&" | "," | ", and" | ", or") {
                break;
            }
            names.push(name.as_str());
            end = name.end();
            phrases.next();
        }
        let before = text[..phrase.start()].trim_end_matches([' ', '\t']);
        // "Don't prefer" denies a preference without asking to avoid the
        // band. Discard the entire list, including any uncued later items.
        if m.get(2).is_some() && negated(before) {
            continue;
        }
        let after = text[end..].trim_start_matches([' ', '\t']);
        let standalone = (before.is_empty() || before.ends_with([',', ';', '.', '\n']))
            && (after.is_empty() || after.starts_with([',', ';', '.', '!', '\n']));
        let target = if m.get(1).is_some() {
            &mut draft.avoided_times
        } else if m.get(2).is_some()
            || matches!(names[0], "morning person" | "night owl")
            || (standalone && names[0].ends_with('s'))
        {
            &mut draft.preferred_times
        } else {
            continue;
        };
        let times = target.get_or_insert_with(Vec::new);
        for name in names {
            let bands: &[DraftTime] = match name {
                "early morning" | "early mornings" => &[EarlyMorning],
                "morning person" | "mornings" => &[EarlyMorning, Morning],
                "morning" => &[Morning],
                "midday" => &[Midday],
                "afternoon" | "afternoons" => &[Afternoon],
                "evening" | "evenings" => &[Evening],
                "night owl" => &[Afternoon, Evening, Night],
                _ => &[Night],
            };
            for band in bands {
                if !times.contains(band) {
                    times.push(*band);
                }
            }
        }
    }
}

fn seat_policy(text: &str) -> Option<DraftSeats> {
    fn assertion(pattern: &str) -> Regex {
        Regex::new(&format!(
            r"(?x)^(?:please\s+)?(?:i(?:['’]?m|\s+am)?\s+)?(?:{pattern})(?:\s+please)?$"
        ))
        .unwrap()
    }

    const WAIT: &str = r"wait[-\s]?lists?";
    const OK: &str = r"(?:ok(?:ay)?|fine|acceptable|allowed)";
    static REJECT: LazyLock<Regex> = LazyLock::new(|| {
        assertion(&format!(
            r"(?:no|avoid|skip|exclude|without
                |(?:never|don['’]?t|do\s+not|can['’]?t|cannot|won['’]?t)\s+(?:want|allow|accept|include)
                |(?:not|never)\s+{OK}\s+with)\s+(?:(?:any|a|the)\s+)?{WAIT}
              | {WAIT}\s+(?:(?:are|is)\s+)?(?:not|never)\s+{OK}"
        ))
    });
    static ACCEPT: LazyLock<Regex> = LazyLock::new(|| {
        assertion(&format!(
            r"(?:
                {WAIT}\s+(?:(?:are|is)\s+)?{OK}
              | (?:{OK}\s+with|allow|accept|include|(?:don['’]?t|do\s+not)\s+mind)
                \s+(?:(?:a|the)\s+)?{WAIT}
            )(?:\s+if\s+no\s+open\s+seats?)?"
        ))
    });
    static OPEN_ONLY: LazyLock<Regex> = LazyLock::new(|| {
        assertion(
            r"(?:only|(?:only\s+)?(?:need|require|want)(?:\s+only)?)\s+
                (?:(?:classes|sections)\s+with\s+)?open\s+seats?
              | open\s+seats?(?:\s+(?:only|required))?",
        )
    });
    // A question is not an assertion. Match each remaining clause in full so
    // an acceptance cannot be extracted from inside a negation.
    if !text.contains("wait") && !text.contains("open seat") {
        return None;
    }
    let mut policy = None;
    for sentence in text.split_inclusive(['.', '!', '?', ';', '\n']) {
        if sentence.ends_with('?') {
            continue;
        }
        for clause in clauses_of(sentence.trim_end_matches('!')) {
            if REJECT.is_match(&clause) {
                return Some(DraftSeats::OpenSeatsOnly);
            }
            if ACCEPT.is_match(&clause) {
                policy = Some(DraftSeats::WaitlistOk);
            } else if OPEN_ONLY.is_match(&clause) {
                policy.get_or_insert(DraftSeats::OpenSeatsOnly);
            }
        }
    }
    policy
}

fn extract(text: &str) -> PreferencesDraft {
    let lower = text.to_ascii_lowercase();
    let mut draft = PreferencesDraft {
        days_off: days_off(&lower),
        seats: seat_policy(&lower),
        ..Default::default()
    };
    time_limits(&lower, &mut draft);
    if lower.contains("lunch") || lower.contains("meal") {
        draft.wants_lunch = Some(true);
    }
    time_bands(&lower, &mut draft);
    daily_limits(&lower, &mut draft);
    if lower.contains("fewer days") || lower.contains("long weekend") {
        draft.layout = Some(DraftLayout::FewerDays);
    }
    if lower.contains("spread") {
        draft.layout = Some(DraftLayout::SpreadOut);
    }
    if lower.contains("back to back") || lower.contains("back-to-back") {
        draft.breaks = Some(DraftBreaks::AvoidBackToBack);
    }
    if lower.contains("walk") {
        draft.breaks = Some(DraftBreaks::TimeToWalk);
    }
    if lower.contains("online") {
        draft.format = Some(DraftFormat::Online);
    } else if lower.contains("hybrid") {
        draft.format = Some(DraftFormat::Hybrid);
    } else if lower.contains("in person") || lower.contains("in-person") {
        draft.format = Some(DraftFormat::InPerson);
    }
    draft
}

fn clock_string(minutes: i32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

// Capture the whole meridiem token, even when malformed. Otherwise the
// boundary after "5" in "5 amx" lets the regex skip the suffix entirely.
const CLOCK: &str =
    r"\b(?:noon|midnight|[0-9]{1,2}(?::[0-9]{1,2}|[0-9]{2})?(?:\s*[ap]\.?\s*m\w*)?)\b";
const DAY: &str = r"\b(?:mon(?:days?)?|tue(?:s|sdays?)?|wed(?:nesdays?)?|thu(?:r|rs|rsdays?)?|fri(?:days?)?|sat(?:urdays?)?|sun(?:days?)?)\b";
const DAY_JOIN: &str = r"(?:\s*,\s*(?:(?:and|or)\s+)?|\s+(?:and|or)\s+|\s*&\s*)";
const DAY_TIME_SEP: &str = r"(?:\s+|\s*[,:]\s*)";
const INTERVAL_PREFIX: &str = r"(?:at\s+)?(?:(?:about|around|roughly)\s+)?(?:\(\s*)?";
const CLASS_NOUN: &str = r"(?:class(?:es)?|courses?|lectures?|sections?)";
// Class words that a denied presence rules out.
const SCHOOL_NOUN: &str =
    r"(?:class(?:es)?|courses?|lectures?|sections?|labs?|seminars?|recitations?|discussions?)";
const OFF_PREFIX: &str = r"(?:no class(?:es)?(?: on)?|nothing on|skip|no|free)";
const OFF_SUFFIX: &str = r"(?:off|free|without classes|(?:so )?i (?:need|want) (?:them )?off)\b";
const END_CUE: &str =
    "done by|out by|end by|finish by|before the end|no classes after|nothing after|no later than";
const START_CUE: &str = "before|no earlier than|start after";

fn day_list() -> String {
    format!(r"{DAY}(?:{DAY_JOIN}{DAY})*")
}

// Recognize an interval before validating either clock. A malformed start
// such as "from 6:xx" or "6:xx-8pm" still qualifies the weekday.
fn interval_intro() -> String {
    format!(r"(?:from\b|between\b|(?:{CLOCK}\.?|[0-9][a-z0-9:./]*)\s*(?:{DASH_CLASS}|to\b))")
}

// A clock range, as opposed to "from campus".
fn timed() -> String {
    format!(
        r"(?:(?:from|between)\s+(?:[0-9]|noon\b)|(?:{CLOCK}\.?|[0-9][a-z0-9:./]*)\s*(?:{DASH_CLASS}|to\b))"
    )
}

const BAND_NAME: &str =
    r"(?:(?:early|late)\s+)?(?:mornings?|midday|afternoons?|evenings?|nights?)\b";

// Whether a weekday after this text starts its own clause. "On Mondays, done
// by 5" is about Monday, but "I work Mondays, done by 5" makes two requests.
fn opens_clause(before: &str) -> bool {
    static OPENING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(?:^|[,;:.!?\n]|\b(?:and|but|or|so|also|plus|because|then))",
            r"[ \t]*(?:(?:on|every|each|for)[ \t]+)?$",
        ))
        .unwrap()
    });
    OPENING.is_match(before)
}

fn weekday_clauses(text: &str) -> String {
    const INTRO: &str = concat!(
        r"(?:(?:(?:i\s+)?(?:really\s+)?(?:need|have|want|prefer|would like)|i['’]?d like)\s+",
        r"(?:(?:(?:all|my|the|first|last)\s+)*(?:class(?:es)?|courses?|lectures?|day|schedule)\s+)?to",
        r"|(?:i\s+)?(?:really\s+)?must|please|ideally)\s+(?:be\s+)?",
    );
    static LIMIT: LazyLock<String> = LazyLock::new(|| {
        format!(
            r"(?:{INTRO})?(?:no class(?:es)?\s+|nothing\s+)?(?:{START_CUE}|{END_CUE}|after)\s+{CLOCK}"
        )
    });
    // A predicate on each side of a day list starts a new clause at the last
    // day. Split before extracting either wish so the two cannot share days.
    // "Work Monday, Tuesday 6-8pm" has only one predicate and stays together.
    static DISTINCT: LazyLock<Regex> = LazyLock::new(|| {
        let days = day_list();
        let limit = LIMIT.as_str();
        let interval = format!(r"{DAY_TIME_SEP}{INTERVAL_PREFIX}{}", interval_intro());
        let range =
            format!(r"{CLOCK}\.?\s*(?:{DASH_CLASS}|to|and)\s*{CLOCK}\.?\s+(?:on|every|each)");
        let first = format!(r"(?:{OFF_PREFIX}|{limit}(?:\.?\s+on)?|{range})\s+{days}");
        // A bare "before" or "after" can qualify the whole list ("no
        // classes on Monday and Tuesday after 5"). A new predicate or a
        // marked weekday heading belongs to the last day alone.
        let heading = format!(r"\s*[,:]\s*{limit}");
        let predicate = format!(r"\s+(?:{INTRO}|(?:no class(?:es)?|nothing)\s+){limit}");
        let command = format!(r"\s+(?:{END_CUE}|no earlier than|start after)\s+{CLOCK}");
        let subject = format!(
            r"\s+(?:i(?:['’]\w+)?|my)\s(?:[^,;.!?\n]*?\s)?(?:{limit}|{})",
            timed()
        );
        let second = format!(
            r"{DAY}(?:\s+{OFF_SUFFIX}|{interval}|{heading}|{predicate}|{command}|{subject})"
        );
        Regex::new(&format!(r"(?i)\b({first}){DAY_JOIN}({second})")).unwrap()
    });
    let clauses = DISTINCT.replace_all(text, "$1; $2");
    drop_headed_limits(&drop_trailing_day_limits(&clauses))
}

// Survey limits and time bands apply to every day. Remove the ones tied to a
// weekday, with their firmness cues, before grounding. This handles requests
// that name the day last, as in "I can't start before 10 on Mondays".
fn drop_trailing_day_limits(text: &str) -> String {
    static LIMITED: LazyLock<Regex> = LazyLock::new(|| {
        let days = day_list();
        let limit = format!(
            r"(?:(?:no class(?:es)?|nothing)\s+)?(?:{START_CUE}|{END_CUE}|after)\s+{CLOCK}(?:\s+(?:and|or)\s+(?:before|after)\s+{CLOCK})?"
        );
        let band = format!(
            r"(?:(?:avoid|no|dislike|want|prefer|like|love)\s+)?(?:any\s+)?{BAND_NAME}(?:\s+class(?:es)?)?"
        );
        Regex::new(&format!(
            r"(?i)\b(?:{limit}(?:\.?\s+(on|every|each))?|{band}\s+(?:on|every|each))\s+{days}(?:\s+(?:in the\s+)?{BAND_NAME})?"
        ))
        .unwrap()
    });
    static NEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^(?:\s+({OFF_SUFFIX})|{DAY_TIME_SEP}{INTERVAL_PREFIX}{})",
            interval_intro()
        ))
        .unwrap()
    });
    static CLAUSE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[,;.!?\n]|\b(?:and|but|or|so|because)\b").unwrap());
    static SUBJECT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:i|my|can['’]?t|cannot|must|need|please)\b").unwrap());
    static OTHER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?i){DAY}|{}", timed())).unwrap());
    let mut kept = String::with_capacity(text.len());
    let mut at = 0;
    for m in LIMITED.captures_iter(text) {
        let limit = m.get(0).unwrap();
        // The weekday can start the next wish ("done by 5 Fridays off") or
        // a commitment ("evenings on Tuesdays 6-8pm").
        let mut end = limit.end();
        if let Some(next) = NEXT.captures(&text[end..]) {
            let Some(on) = m.get(1) else {
                continue;
            };
            if next.get(1).is_none() {
                // Keep the weekday and its hours for take_blocks. The
                // preceding limit explicitly named this day, so omit it.
                end = on.end();
            }
        }
        let mut before = &text[at..limit.start()];
        let clause = CLAUSE.find_iter(before).last().map_or(0, |c| c.end());
        let request = before[clause..].trim_start();
        if SUBJECT.is_match(request) && !OTHER.is_match(request) {
            before = &before[..clause];
        }
        kept.push_str(before);
        kept.push(' ');
        at = end;
    }
    kept.push_str(&text[at..]);
    kept
}

// Scope every limit after a weekday heading, up to the end of its clause.
fn drop_headed_limits(text: &str) -> String {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)\b(?:(?:({OFF_PREFIX})|on|every|each|for)\s+)?{}",
            day_list()
        ))
        .unwrap()
    });
    // "No classes on Monday mornings and Fridays" still excludes Friday.
    static WHOLE_DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^(\s*,?\s*(?:and|or|&)\s+)(?:on\s+)?{}\s*(?:$|[,;.!?\n])",
            day_list()
        ))
        .unwrap()
    });
    let mut kept = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(m) = HEADING.captures_at(text, at) {
        let heading = m.get(0).unwrap();
        let excluded = m.get(1).is_some();
        kept.push_str(&text[at..heading.start()]);
        at = heading.start();
        let rest = &text[heading.end()..];
        let opens = opens_clause(&text[..heading.start()]);
        let scoped = headed_limits(rest, excluded, opens);
        for (start, end) in &scoped {
            // The first request takes the heading with it.
            let start = if *start == 0 {
                heading.start()
            } else {
                heading.end() + start
            };
            kept.push_str(&text[at..start]);
            kept.push(' ');
            at = heading.end() + end;
        }
        if at < heading.end() {
            kept.push_str(heading.as_str());
            at = heading.end();
        } else if excluded {
            if let Some(join) = WHOLE_DAY.captures(&text[at..]) {
                kept.push_str("; no classes on ");
                at += join[1].len();
            }
        }
    }
    kept.push_str(&text[at..]);
    kept
}

// Byte ranges after a weekday heading that hold limits for that day. A range
// at zero includes the heading.
fn headed_limits(rest: &str, excluded: bool, opens: bool) -> Vec<(usize, usize)> {
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:\s*([,:])\s*|\s+)",
            r"(?:(?:ideally|preferably|hopefully|if possible|if i can|please|however)\b\s*,?\s*)?",
        ))
        .unwrap()
    });
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)\b(?:{START_CUE}|{END_CUE}|after|until|till|past)\s+{CLOCK}"
        ))
        .unwrap()
    });
    static LIMIT_OR_BAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)\b(?:(?:{START_CUE}|{END_CUE}|after|until|till|past)\s+(?:{CLOCK}|(?:lunch|work|practice|class)\b)|{BAND_NAME}(?:\s+(?:off|free)\b)?)"
        ))
        .unwrap()
    });
    static BOUNDARY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[,;!?\n]|\.(?:\s|$)|\b(?:and|but|or)\b").unwrap());
    // A list of limits can share a weekday. "My classes" can continue that
    // list, while "Mondays off and I need to be done by 5" starts again at "I".
    static CONTINUED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:,?\s*(?:and|but|or)\s+|,\s*)").unwrap());
    static NEW_SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^(?:(?:i|my|we)\b|(?:(?:{OFF_PREFIX}|on|every|each)\s+)?{DAY})"
        ))
        .unwrap()
    });
    static MY_CLASSES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?i)^my\s+(?:(?:first|last)\s+)?{CLASS_NOUN}\b")).unwrap()
    });
    // Another day, a commitment or a whole day off ends the heading's scope.
    static UNRELATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^(?:(?:are|is|should be|to be|totally|completely|entirely)\s+)*(?:off|free|without classes)\b|\boff\b|{DAY}|{}",
            timed()
        ))
        .unwrap()
    });
    static HOURS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?i){}", timed())).unwrap());
    static HOURS_NEXT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?i)^\s*,?\s*{}", timed())).unwrap());
    static REASON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:so|because|since|while|though|although|yet)\b").unwrap()
    });
    // After "no classes on Monday", only a direct qualifier narrows the day.
    static QUALIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^\s*(?:(?:that|which|start(?:ing)?|in|at|during|the|any\s?time|please|ideally)\s+)*$",
        )
        .unwrap()
    });
    // "Done by 5 every day" applies to the week, even after a Monday limit.
    static WHOLE_WEEK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\b(?:(?:every|each|any|other|every other)\s+days?|all\s+days|",
            r"(?:all|whole|entire)\s+week|rest of (?:the|my) week)\b",
        ))
        .unwrap()
    });
    static BARE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:before|after)\b").unwrap());
    let mut found = Vec::new();
    let Some(separator) = SEPARATOR.captures(rest) else {
        return found;
    };
    if separator.get(1).is_some_and(|mark| mark.as_str() == ",") && !opens && !excluded {
        return found;
    }
    let mut start = separator.get(0).unwrap().end();
    // "No classes on Mondays, done by 5" makes two requests. A bare "before"
    // or "after" still narrows the day off.
    if excluded
        && separator.get(1).is_some_and(|mark| mark.as_str() == ",")
        && !BARE.is_match(&rest[start..])
    {
        return found;
    }
    let mut first = true;
    loop {
        let cue = if first { &*LIMIT_OR_BAND } else { &*LIMIT };
        let mut scan = start;
        let mut limit_end = None;
        let boundary = loop {
            let boundary = BOUNDARY
                .find_at(rest, scan)
                .map_or(rest.len(), |b| b.start());
            let Some(limit) = cue.find_at(rest, scan).filter(|c| c.start() < boundary) else {
                break boundary;
            };
            let lead = &rest[scan..limit.start()];
            if UNRELATED.is_match(lead)
                || (excluded && first && !QUALIFIER.is_match(lead))
                || (!opens && REASON.is_match(lead))
            {
                break boundary;
            }
            scan = limit.end();
            // Keep the period of "10 a.m." inside the clock.
            if limit.as_str().ends_with(['m', 'M']) && rest[scan..].starts_with('.') {
                scan += 1;
            }
            limit_end = Some(scan);
        };
        if !first && limit_end.is_some() && WHOLE_WEEK.is_match(&rest[start..boundary]) {
            return found;
        }
        // "Tuesday evenings 6-8pm" is a commitment, not an evening preference.
        let commitment = match limit_end {
            Some(end) => {
                HOURS.is_match(&rest[end..boundary.max(end)]) || HOURS_NEXT.is_match(&rest[end..])
            }
            None => UNRELATED.is_match(&rest[start..boundary]),
        };
        match limit_end {
            Some(end) if !commitment => found.push((if first { 0 } else { start }, end)),
            _ if commitment => return found,
            _ => {}
        }
        if !opens && !excluded {
            return found;
        }
        // A whole day off or an unrelated comma clause cannot start a list
        // of weekday limits.
        if limit_end.is_none() && (excluded || rest[boundary..].starts_with(',')) {
            return found;
        }
        let Some(join) = CONTINUED.find(&rest[boundary..]) else {
            return found;
        };
        start = boundary + join.end();
        first = false;
        let next = &rest[start..];
        if NEW_SUBJECT.is_match(next) && !(limit_end.is_some() && MY_CLASSES.is_match(next)) {
            return found;
        }
    }
}

fn weekdays(text: &str) -> Vec<DraftWeekday> {
    let mut days = Vec::new();
    for word in text.split(|c: char| !c.is_ascii_alphabetic()) {
        if let Some(day) = DraftWeekday::parse(word) {
            if !days.contains(&day) {
                days.push(day);
            }
        }
    }
    days
}

fn days_off(text: &str) -> Option<Vec<DraftWeekday>> {
    static OFF: LazyLock<Regex> = LazyLock::new(|| {
        let days = day_list();
        let pattern = format!(r"\b{OFF_PREFIX}\s+({days})|({days})\s+{OFF_SUFFIX}");
        Regex::new(&pattern).unwrap()
    });
    let mut days = Vec::new();
    for m in OFF.captures_iter(text) {
        if free_day_denied(&text[..m.get(0).unwrap().start()]) {
            continue;
        }
        for day in weekdays(m.get(1).or_else(|| m.get(2)).unwrap().as_str()) {
            if !days.contains(&day) {
                days.push(day);
            }
        }
    }
    (!days.is_empty()).then_some(days)
}

// Check the suffix after the greedy clock match. A boundary inside "5/30"
// or "5:30:10" must not let a shorter clock through.
fn ends_clock(suffix: &str) -> bool {
    let rest = suffix.strip_prefix('.').unwrap_or(suffix);
    rest.is_empty()
        || rest.starts_with(char::is_whitespace)
        || rest.starts_with([',', ';', '!', '?', ')'])
}

fn time_limits(text: &str, draft: &mut PreferencesDraft) {
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"\b(?:({END_CUE})|{START_CUE})\s+({CLOCK})")).unwrap()
    });
    for m in LIMIT.captures_iter(text) {
        if !ends_clock(&text[m.get(2).unwrap().end()..]) {
            continue;
        }
        let Some(mut minutes) = minutes_from_clock(&m[2]) else {
            continue;
        };
        if m.get(1).is_some() {
            // The Swift prompt interprets "done by 5" as 17:00. Keep explicit
            // meridiems and zero-padded 24-hour clocks as written.
            if (60..720).contains(&minutes) && bare_hour(&m[2]) {
                minutes += 720;
            }
            draft
                .latest_end
                .get_or_insert_with(|| clock_string(minutes));
        } else {
            draft
                .earliest_start
                .get_or_insert_with(|| clock_string(minutes));
        }
    }
}

fn bare_hour(clock: &str) -> bool {
    let hour = clock.split([':', '.']).next().unwrap_or_default();
    let compact = clock.len() <= 4 && clock.bytes().all(|b| b.is_ascii_digit());
    !hour.starts_with('0') && (hour.len() <= 2 || compact) && !clock.contains(['a', 'p'])
}

// Resolve a typed range. `band` is a part of the day named before it, as in
// "Tuesday evenings 7-9".
fn block_range(from: &str, to: &str, band: Option<&str>) -> Option<(i32, i32)> {
    const NOON: i32 = 12 * 60;
    // A shift that starts from 5:00 can finish after noon. Longer spans,
    // such as 6:30-6, are too ambiguous to guess.
    let daytime = |start: i32, end: i32| start >= 5 * 60 && end - start <= 11 * 60;
    let mut start = minutes_from_clock(from)?;
    let mut end = minutes_from_clock(to)?;
    if bare_hour(from) && bare_hour(to) && start < 13 * 60 && end < 13 * 60 {
        let named = |name| band.is_some_and(|b| b.contains(name));
        let evening = named("evening") || named("night");
        if end < start && end < NOON {
            end += NOON;
            if evening || !daytime(start, end) {
                return None;
            }
        } else if start < end && start < NOON {
            // "1-5" and "6-8" are far likelier in the afternoon or evening
            // than before dawn. From 7:00, or for "6-12", keep the morning.
            let early = start < 5 * 60 || (start < 7 * 60 && end < NOON);
            if evening || (early && !named("morning")) {
                start += NOON;
                end += NOON;
            }
        }
    } else if bare_hour(to) && end < start && end < NOON {
        // Share a leading PM or finish a morning shift in the afternoon.
        if from.contains(['a', 'p']) || from == "noon" {
            end += NOON;
        }
    } else if bare_hour(from) && start < NOON && (to.contains('p') || to == "midnight") {
        // Share PM when it gives an increasing interval (6-8pm). Otherwise
        // allow a morning start for 8-5pm or 11-1pm, but reject 6:30-6pm.
        if start + NOON < end {
            start += NOON;
        } else if !daytime(start, end) {
            return None;
        }
    }
    (start < end && end <= 24 * 60).then_some((start, end))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Commitment,
    Exclusion,
    // Everything except the named hours is excluded.
    Exception,
}

// "Free except 6-8" and "no classes outside 9-5" turn the hours around.
const EXCEPT: &str =
    r"(?:except(?:ing)?|excluding|unless|outside|other than|besides|apart from|aside from)";

// Where the last clause of a request starts. A denial does not carry past
// "because", or past a new subject as in "not a morning person I have choir".
// "Or" alone does not end it: "I can't work or study" denies both.
fn last_clause(words: &str) -> usize {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(?:so|because|since|while|though|although|yet|but|except(?:\s+(?:for|when))?)\b",
        )
        .unwrap()
    });
    static SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\w'’]+)\s+(i)\b").unwrap());
    let subjects = SUBJECT.captures_iter(words).filter_map(|m| {
        // "Don't think I work" still denies the shift.
        let same = matches!(
            &m[1],
            "think" | "believe" | "say" | "feel" | "that" | "way" | "if" | "know" | "sure"
        );
        (!same).then(|| m.get(2).unwrap().start())
    });
    BREAK
        .find_iter(words)
        .map(|m| m.end())
        .chain(subjects)
        .filter(|start| !words[*start..].trim().is_empty())
        .max()
        .unwrap_or(0)
}

// "Don't have to be at the gym" denies an obligation, not the hours.
fn no_obligation(words: &str) -> bool {
    static OBLIGATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:(?:not|never|{CONTRACTION})\s+(?:\w+\s+){{0,2}}?(?:have|need|required)\s+to|needn['’]?t|need not)\b"
        ))
        .unwrap()
    });
    OBLIGATION.is_match(words)
}

// "Not available", "can't be on campus" and "don't schedule anything" rule
// out the hours. "Can't be at work" only denies a commitment.
fn unavailable(words: &str) -> bool {
    static DIRECT: LazyLock<Regex> = LazyLock::new(|| {
        let deny = format!(r"\b(?:no way|not|never|cannot|unable|{CONTRACTION})\s+");
        let cannot = r"\b(?:can['’]?t|cannot|can not)";
        let adverbs = r"(?:(?:please|ever|really|actually|even|just|possibly|truly)\s+)*";
        Regex::new(&format!(
            r"(?x)
            {deny}(?:\w+\s+){{0,3}}?(?:available|free|open\s+(?:to|for))\b
            | {deny}(?:(?:on|at|in)\s+(?:campus|town|school)|here|there|around)\b
            | {deny}{adverbs}(?:schedule|book|put|assign|give\s+me)\b
            | {cannot}\s+{adverbs}(?:do|take|attend|have)\s+anything\b
            | {deny}want\s+(?:\w+\s+){{0,2}}?anything\b
            | {cannot}\s*$",
            deny = deny.replace(' ', r"\s"),
            cannot = cannot.replace(' ', r"\s"),
        ))
        .unwrap()
    });
    // Only school, or no place at all, rules out classes. "Won't be at the
    // gym" and "won't be babysitting" leave the hours open.
    static PRESENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r"\b(?:no way|not|never|cannot|unable|{})\s+(?:\w+\s+){{0,3}}?",
                r"(?:be|come|make it|stay|commute|get to)",
                r"(?:\s+(?:able to|be|come|make it|stay|commute|get|attend|take|do|have|",
                r"back|over|physically|stuck|at|in|on|to|the|my|a|any))*",
                r"(?:\s+(?:(?:\w+\s+)?campus|school|town|there|here|around|late|anything|{})\b|\s*$)",
            ),
            CONTRACTION, SCHOOL_NOUN
        ))
        .unwrap()
    });
    DIRECT.is_match(words) || PRESENCE.is_match(words)
}

// Words that can come between a subject and "free" or "nothing".
const ADVERBS: &str = concat!(
    r"(?:(?:usually|always|generally|mostly|normally|typically|completely|totally|entirely|",
    r"fully|often|also|only|really|basically|currently|actually|almost|pretty much|probably|",
    r"otherwise|sometimes|still|just|all|both|now|regularly)\s+)*",
);

// "I'm usually free" and "I have nothing" describe the student's own week.
// "I want nothing on Mondays" and "my schedule should be free" ask for
// something, and "I'm not free" denies it.
fn own_time(words: &str) -> bool {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[,;:.!?\n]|\b(?:and|but|or|so|because|since|while|though|although)\b").unwrap()
    });
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:want|wish|prefer\w*|hope|hoping|like|love|need|goal|ideal(?:ly)?|",
            r"please|make sure|ensure|to have)\b",
        ))
        .unwrap()
    });
    static OWN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r"(?:\b(?:\w+['’](?:m|re|s)|im|am|are|is)|(?:['’]ll|\bwill) be)\s+{0}(?:free|clear)\s*$|",
                r"\b(?:have|has|got|there['’]s|there is)\s+{0}nothing(?:\s+on)?\s*$",
            ),
            ADVERBS
        ))
        .unwrap()
    });
    let clause = BREAK.split(words).last().unwrap_or_default();
    OWN.is_match(clause) && !REQUEST.is_match(clause)
}

// Words for something the student has on.
const COMMITMENT: &str = concat!(
    r"(?:work(?:ing)?|shifts?|jobs?|co-?ops?|co op|internships?|interning|research|clinicals?|",
    r"on call|busy|booked|unavailable|occupied|commitments?|plans|errands|",
    r"meetings?|appointments?|interviews?|office hours|study groups?|clubs?|rotc|",
    r"teach(?:ing)?|coach(?:ing)?|tutor(?:ing)?|volunteer(?:ing)?|babysit(?:ting)?|",
    r"child ?care|day ?care|training|practices?|rehearsals?|choir|band|orchestra|lessons?|recitals?|",
    r"therapy|counseling|doctor|dentist|church|temple|mosque|synagogue|bible study|",
    r"gym|workouts?|sports?|games?|soccer|football|basketball|baseball|softball|volleyball|",
    r"hockey|lacrosse|rugby|tennis|squash|badminton|golf|swim(?:ming)?|track|cross country|",
    r"rowing|crew|wrestling|boxing|fencing|gymnastics|cheer(?:leading)?|dance|ballet|yoga|",
    r"karate|climbing|running|family|breakfast|brunch|lunch|dinner)",
);

// Class subjects, including those whose names contain a commitment word.
const SUBJECT: &str = concat!(
    r"(?:church (?:history|law)|(?:soccer|coaching) theory|research methods|social work|sports? (?:medicine|management)|",
    r"game (?:design|development|theory)|",
    r"math(?:s|ematics)?|calc(?:ulus)?|algebra|geometry|trigonometry|stat(?:s|istics)?|",
    r"chem(?:istry)?|orgo|bio(?:logy|chemistry|chem)?|physics|astronomy|geology|geography|",
    r"(?:\w+ )?sciences?|anatomy|physiology|genetics|neuroscience|nursing|pharmacology|health|",
    r"econ(?:omics)?|psych(?:ology)?|sociology|anthropology|history|philosophy|ethics|logic|",
    r"poli sci|comp sci|politics|government|law|criminology|criminal justice|religion|",
    r"english|writing|composition|literature|linguistics|humanities|journalism|communications?|",
    r"media|film|theat(?:er|re)|music|art|design|drawing|painting|photography|architecture|",
    r"spanish|french|italian|german|chinese|mandarin|japanese|korean|arabic|portuguese|",
    r"russian|latin|greek|hebrew|asl|sign language|",
    r"programming|coding|algorithms|data structures|databases|discrete|robotics|",
    r"(?:\w+ )?engineering|mechanics|statics|dynamics|circuits|thermo(?:dynamics)?|",
    r"business|accounting|finance|marketing|management|entrepreneurship|supply chain|",
    r"animation|education|electives?|gen eds?|honors|capstone|thesis|analytics|theory)",
);

// "I can do after work tutoring" names the tutoring, while "after soccer
// practice" and "after my dinner shift" name one thing to work around.
// `before` and `phrase` are the text on each side of "after".
fn names_later_job(before: &str, phrase: &str) -> bool {
    static VERB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:^|\b(?:do|take|attend|make|manage|accept|to|with|have|some|an?|the|my))\s*$",
        )
        .unwrap()
    });
    static JOB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:after|before|around|between)\s+(?:(?:my|the|our)\s+)?(?:[\w'\-]+\s+)??(?:",
            r"(?:work|shifts?|jobs?|breakfast|brunch|lunch|dinner|practices?|rehearsals?)\s+",
            r"(?:tutoring|teaching|coaching|babysitting|volunteering|child ?care|research|",
            r"choir|band|orchestra|dance|ballet|yoga|karate|climbing|running|swim(?:ming)?|",
            r"soccer|football|basketball|baseball|softball|volleyball|hockey|lacrosse|rugby|",
            r"tennis|squash|badminton|golf|boxing|fencing|gymnastics)|",
            r"(?:shifts?|breakfast|brunch|lunch|dinner|practices?|rehearsals?|gym|workouts?|",
            r"church|choir|band|orchestra|meetings?|lessons?|games?|appointments?|therapy)\s+",
            r"(?:tutoring|babysitting|work(?:ing)?))\b",
        ))
        .unwrap()
    });
    VERB.is_match(before) && JOB.is_match(phrase)
}

// Drop phrases that use a commitment word without naming one: "it works",
// "I have time", "after my shift" and course names such as "social work".
fn without_asides(words: &str) -> String {
    static ASIDE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r"\b(?:after|before|around|between)\s+(?:(?:my|the|our)\s+(?:[\w'\-]+\s+)??)?{0}(?:\s+{0})*\b|",
                r"\b(?:it|that|this|they|those|these|which|what(?:ever)?|anything|something|times?)",
                r"(?:['’]\w+)?\s+(?:\w+\s+){{0,2}}?works?\b|\bworks\b|",
                r"\bi\s+(?:\w+\s+)?have\s+(?:(?:some|a|an|the|free|open|extra|enough|more|only|little|bit|of)\s+)*",
                r"(?:time|availability|openings?|gaps?|room|space|free|nothing)\b|",
                r"\b(?:church (?:history|law)|(?:soccer|coaching) theory|research methods|social work|sports? (?:medicine|management)|",
                r"game (?:design|development|theory))\b",
            ),
            COMMITMENT
        ))
        .unwrap()
    });
    // "Sports marketing" and "family law" are courses when the subject ends
    // the phrase. "Sports medicine club" and "tutoring math" are not.
    static COURSE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:sports?|family|research|games?|dance|band)(\s+{SUBJECT})+(?:\s+(?:[0-9]{{1,4}}|i{{1,3}}|iv|v))?(?:\s+(?:at|from|on))?[\s(:]*$"
        ))
        .unwrap()
    });
    // A family business is a job. "Family business management" is a course.
    static FAMILY_BUSINESS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^family\s+business(?:\s+(?:at|from|on))?[\s(:]*$").unwrap());
    let words = COURSE.replace(words, |m: &Captures| {
        if FAMILY_BUSINESS.is_match(&m[0]) {
            m[0].to_string()
        } else {
            " ".into()
        }
    });
    ASIDE
        .replace_all(&words, |m: &Captures| {
            let start = m.get(0).unwrap().start();
            if names_later_job(&words[..start], &words[start..]) {
                m[0].to_string()
            } else {
                " ".into()
            }
        })
        .into_owned()
}

// "Dance classes" are classes, while "teach classes" is a job.
fn without_class_names(words: &str) -> String {
    static NAMED_CLASS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"\b({COMMITMENT})\s+{SCHOOL_NOUN}\b")).unwrap());
    NAMED_CLASS
        .replace_all(words, |m: &Captures| {
            let job = ["teach", "coach", "tutor", "work"]
                .iter()
                .any(|job| m[1].starts_with(job));
            if job {
                m[0].to_string()
            } else {
                "classes".into()
            }
        })
        .into_owned()
}

// Words that say the student has something on, such as "work", "choir" or
// "I have". Anything else after an exception is not enough to call it one.
fn names_commitment(words: &str) -> bool {
    static EVIDENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b{COMMITMENT}\b|\bi\s+(?:\w+\s+)?have\b|\bi['’]?m\s+at\b"
        ))
        .unwrap()
    });
    EVIDENCE.is_match(&without_asides(words))
}

// "I can take classes" and "I'm happy to do" offer the hours, so a denial
// or a named commitment must be ruled out by the caller.
fn offers_hours(words: &str) -> bool {
    static OFFER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:can|could)\s+(?:\w+\s+)?(?:do|take|attend|make|manage|accept)\b|",
            r"\b(?:happy|glad|willing|fine|okay|ok|comfortable)\s+(?:to|with)\b",
        ))
        .unwrap()
    });
    OFFER.is_match(words)
}

// "I can take classes around my job" offers the hours. "I'm happy to work"
// does not.
fn offers_only(words: &str) -> bool {
    static AROUND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(?:after|before|around|between|over|during|through|without|outside|instead)\b",
        )
        .unwrap()
    });
    // What is offered, as in "I can take classes over dinner".
    static OFFERED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:{SCHOOL_NOUN}|{SUBJECT}|something|anything|them)\b"
        ))
        .unwrap()
    });
    // Without that, the next words must name a time to work around, as
    // in "during practice". "After school tutoring" names the job itself.
    static OBSTACLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^\w+\s+(?:of\s+)?(?:(?:my|our)\b|(?:the\s+)?{COMMITMENT}\s*$)"
        ))
        .unwrap()
    });
    // "Take over a shift" and "make it through practice" are single verbs.
    // "Do over the shift" is too, but "do over lunch" names a time.
    static PHRASAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:take\s+over\b|make\s+it\s+through\b|",
            r"do\s+over\s+(?:(?:my|our|the|an?)\s+)?(?:\w+\s+)?(?:shifts?|jobs?|work)\b)",
        ))
        .unwrap()
    });
    let words = without_class_names(&without_asides(words));
    let offer = AROUND
        .find_iter(&words)
        .filter(|m| {
            OFFERED.is_match(&words[..m.start()])
                || (OBSTACLE.is_match(&words[m.start()..])
                    && !PHRASAL
                        .find_iter(&words)
                        .any(|verb| verb.range().contains(&m.start()))
                    && !names_later_job(&words[..m.start()], &words[m.start()..]))
        })
        .map(|m| &words[..m.start()])
        .find(|offer| offers_hours(offer))
        .unwrap_or(&words);
    offers_hours(offer) && !names_commitment(offer)
}

// Read the words between an exception to a free day and its hours. A
// commitment there blocks only its own hours. "No classes except 2-4pm"
// offers the hours, while "I'm free except 2-4pm" takes them away. `None`
// means the words name neither a class nor a commitment.
fn excepted(words: &str, own: bool) -> Option<(Activity, usize)> {
    static LEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:(?:for|of|when|if|during|at|on|from|that)\s+)*").unwrap()
    });
    static OFFERED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:can|could|may|might|would|will)\s+(?:\w+\s+)?",
            r"(?:do|make|take|attend|have|come|manage|accept)\b|['’]m\s+(?:\w+\s+)?(?:free|available|open)\b",
        ))
        .unwrap()
    });
    static DENIED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"\b(?:not|never|cannot|{CONTRACTION})\b")).unwrap());
    // Words that only describe the hours, such as "maybe in the afternoon".
    static HOURS_ONLY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r"^(?:[\s(:]*(?:(?:after|before|around)\s+(?:work|school|lunch|dinner)|{}|",
                r"it['’]?s|they['’]?re|(?:it|they|is|are|for|of|in|at|on|the|a|an|my|any|some|",
                r"something|anything|only|just|maybe|possibly|perhaps|about|around|roughly|",
                r"hours?|times?|slots?|windows?|blocks?|periods?|ones?|free|available|open)\b))*[\s(:]*$",
            ),
            BAND_NAME
        ))
        .unwrap()
    });
    // Wording that keeps a class exception, such as "unless it fits".
    static STILL_OFFERED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r"^(?:[\s(:]*(?:{}|i|i['’]?m|it['’]?s|they['’]?re|(?:it|that|this|they|these|those|is|are|be|",
                r"if|when|for|of|in|at|on|the|a|an|my|any|some|something|anything|only|just|",
                r"maybe|possibly|perhaps|ideally|preferably|hopefully|absolutely|really|about|around|",
                r"roughly|hours?|times?|slots?|windows?|blocks?|periods?|ones?|free|available|open|",
                r"early|earlier|late|later|online|remote|virtual|hybrid|in[ \-]person|",
                r"fits?|starts?|starting|meets?|meeting|ends?|runs?|required|mandatory|necessary|",
                r"needed|possible|allowed|okay|ok|fine|good|after|before)\b))*[\s(:]*$",
            ),
            BAND_NAME
        ))
        .unwrap()
    });
    static SUBJECTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"\b{SUBJECT}\b")).unwrap());
    static CLASS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:{CLASS_NOUN}|labs?|seminars?|recitations?|discussions?|[a-z]{{2,4}}\s?[0-9]{{4}})\b"
        ))
        .unwrap()
    });
    // "I have a class" and "I teach a class" are commitments all the same.
    static COMMITTED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:work|teach|coach|tutor|volunteer)(?:ing)?\b|\b(?:shifts?|jobs?|co-?op|internship)\b|",
            r"\b(?:i|we)\s+(?:(?:already|also|usually|always)\s+)?(?:have|attend|take)\b",
        ))
        .unwrap()
    });
    // Either a course or an event, so do not guess.
    static UNCLEAR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:church music|dance performance)[\s(:]*$").unwrap());
    let lead = LEAD.find(words).map_or(0, |m| m.end());
    let rest = &words[lead..];
    if !own && UNCLEAR.is_match(rest) {
        return None;
    }
    if OFFERED.is_match(rest) && !DENIED.is_match(rest) {
        return Some((Activity::Exception, 0));
    }
    // After an exception to a class exclusion, only a commitment or a denial
    // blocks the named hours.
    let evidence = own || names_commitment(rest) || DENIED.is_match(rest);
    if !HOURS_ONLY.is_match(rest) && evidence && (!CLASS.is_match(rest) || COMMITTED.is_match(rest))
    {
        if let Some((kind, start)) = activity(rest, false, true) {
            return Some((kind, lead + start));
        }
    }
    if own {
        return Some((Activity::Exclusion, 0));
    }
    // Keep the exception for class subjects and for words that describe an
    // offer. Do not guess what an unfamiliar word means.
    let offered = evidence
        || CLASS.is_match(rest)
        || SUBJECTS.is_match(rest)
        || offers_hours(rest)
        || STILL_OFFERED.is_match(&without_asides(rest));
    offered.then_some((Activity::Exception, 0))
}

// Read words that can list several classes, as in "except math and family law
// 2-4pm". Every item must be a class for the list to keep the exception.
fn excepted_list(words: &str, own: bool) -> Option<(Activity, usize)> {
    if !own && lists_classes(words) {
        return Some((Activity::Exception, 0));
    }
    excepted(words, own)
}

fn lists_classes(words: &str) -> bool {
    static JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:and|or)\b").unwrap());
    JOIN.is_match(words)
        && JOIN.split(words).all(|item| {
            !item.trim().is_empty()
                && matches!(excepted(item, false), Some((Activity::Exception, _)))
        })
}

// Read the words that describe a weekday's hours, and where their clause
// starts. "Tuesdays I work 9-5" is a commitment and "Tuesdays I can't do 9-5"
// excludes the time. A wish for classes, a denied activity or a separate
// request reserves nothing. `after_day` marks words between the weekday and
// its hours. Before the weekday, "after" and "open" can be part of a name.
fn activity(words: &str, after_day: bool, opens: bool) -> Option<(Activity, usize)> {
    static OTHER_DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"^\s*(?:(?:are|is)\s+)?(?:off|free)\b|{DAY}")).unwrap()
    });
    static SEPARATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:off|free|available|open|before|after|by|until)\b|\bclear\s*$").unwrap()
    });
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:off|free|available|open)\s*$|\bfree time\b|\bopen\s+(?:to|for)\b|",
            r"\b(?:free|available)\s+(?:for|to|after|before)\b|",
            r"\b(?:i['’]?m|am|are|is|be)\s+(?:\w+\s+){0,2}?(?:free|available|clear)\b",
        ))
        .unwrap()
    });
    static JOIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:and|but|or|so|because)\b").unwrap());
    static LEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\s+(?:on|every|each))?\s*$").unwrap());
    static EXCEPTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b{EXCEPT}(?:\s+(?:for|of|at|on|from|during|if|it['’]?s))*\s*$"
        ))
        .unwrap()
    });
    static WELCOME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:any\s?time|whenever|free|available|open|{CLASS_NOUN})\b"
        ))
        .unwrap()
    });
    static KEPT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:not|never|cannot|{CONTRACTION})\s+(?:\w+\s+){{0,3}}?(?:miss|skip|reschedule|forget)\b"
        ))
        .unwrap()
    });
    // "Can't do 6-8" excludes those hours. "Can't do my shift 6-8"
    // denies the shift, so the verb must lead directly into the hours.
    static EXCLUSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(?:nothing|avoid)\b|\bno\s+(?:free\s+)?time\s*$|\b(?:can['’]?t|cannot|can not|no)\s+(?:do|make|attend|have)\s*$",
        )
        .unwrap()
    });
    static DENIED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"\b(?:no|not|never|cannot|{CONTRACTION})\b")).unwrap()
    });
    static CLASS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"\b{CLASS_NOUN}\b")).unwrap());
    static WISH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b(?:want|prefer|like|love|need)\b(?:.*\b{CLASS_NOUN}\b|(?:\s+(?:to|be|only))*\s*$)"
        ))
        .unwrap()
    });
    let words = &words[..LEAD.find(words).map_or(words.len(), |m| m.start())];
    if after_day && (OTHER_DAY.is_match(words) || (!opens && JOIN.is_match(words))) {
        return None;
    }
    if let Some(except) = EXCEPTION.find(words) {
        let rule = &words[..except.start()];
        // "Any time except 6-8" excludes the hours. "No classes except 6-8"
        // keeps them, and frees nothing else when it comes before the day.
        return if own_time(rule) || (!DENIED.is_match(rule) && WELCOME.is_match(rule)) {
            Some((Activity::Exclusion, 0))
        } else {
            activity(rule, after_day, opens)
                .filter(|(kind, _)| after_day && *kind == Activity::Exclusion)
                .map(|(_, start)| (Activity::Exception, start))
        };
    }
    // "I can take classes after I finish my shift" offers the hours.
    static AFTER_I: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.*)\b(?:after|before|once)\s+i\b").unwrap());
    if let Some(found) = AFTER_I.captures(words) {
        let offer = &found[1][last_clause(&found[1])..];
        if offers_only(offer) && !DENIED.is_match(offer) {
            return None;
        }
    }
    let start = last_clause(words);
    let clause = &words[start..];
    if let Some(kept) = KEPT.find(clause) {
        return Some((Activity::Commitment, start + kept.end()));
    }
    if no_obligation(clause) {
        return None;
    }
    if unavailable(clause) {
        return Some((Activity::Exclusion, start));
    }
    if offers_only(clause) && !DENIED.is_match(clause) {
        return None;
    }
    let separate = if after_day { &*SEPARATE } else { &*OPEN };
    let kind = if separate.is_match(clause) {
        return None;
    } else if EXCLUSION.is_match(clause) {
        Activity::Exclusion
    } else if let Some(denial) = DENIED.find(clause) {
        if !CLASS.is_match(&clause[denial.end()..]) {
            return None;
        }
        Activity::Exclusion
    } else if WISH.is_match(clause) {
        return None;
    } else {
        Activity::Commitment
    };
    Some((kind, start))
}

// The parts of a day outside the given hours.
fn rest_of_day(mut hours: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    hours.sort_unstable();
    let mut rest = Vec::new();
    let mut from = 0;
    for (start, end) in hours {
        if start > from {
            rest.push((from, start));
        }
        from = from.max(end);
    }
    if from < 24 * 60 {
        rest.push((from, 24 * 60));
    }
    rest
}

static RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:(from|between)\s+)?({CLOCK})\.?\s*({DASH_CLASS}|to|and)\s*({CLOCK})"
    ))
    .unwrap()
});

// Read a typed range at the start of the text.
fn read_range(text: &str, band: Option<&str>) -> Option<(i32, i32)> {
    let range = RANGE.captures(text)?;
    let between = range.get(1).is_some_and(|word| word.as_str() == "between");
    let mismatched = match &range[3] {
        "and" => !between,
        "to" => between,
        _ => false,
    };
    if mismatched || !ends_clock(&text[range.get(0).unwrap().end()..]) {
        return None;
    }
    block_range(&range[2], &range[4], band)
}

// "Tuesdays I take 2-3 classes" counts classes, not hours of the day.
static COUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:class(?:es)?|courses?|sections?|hours?|hrs?|days?|times|credits?)\b")
        .unwrap()
});

// A later range after an exception, with the words that describe it.
struct NextRange<'a> {
    words: &'a str,
    words_start: usize,
    start: usize,
    end: usize,
}

// Read one more range joined to the last, as in "except work 2-4pm and choir
// 6-8pm". "And work 6-8pm on Tuesdays" belongs to Tuesday.
fn next_range(text: &str, at: usize) -> Option<NextRange<'_>> {
    static MORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^{DAY_JOIN}((?:[^\s,;:.!?()]+\s+){{0,4}}?)({})",
            timed()
        ))
        .unwrap()
    });
    static OTHER_DAY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^\.?\s+(?:on|every|each)\s+{DAY}")).unwrap());
    let found = MORE.captures(&text[at..])?;
    let words = found.get(1).unwrap();
    let start = at + found.get(2).unwrap().start();
    // Consume an unreadable range too, so the caller can reject it.
    let end = range_end_at(text, start).unwrap_or(at + found.get(0).unwrap().end());
    if has_day(words.as_str()) || COUNT.is_match(&text[end..]) || OTHER_DAY.is_match(&text[end..]) {
        return None;
    }
    Some(NextRange {
        words: words.as_str(),
        words_start: at + words.start(),
        start,
        end,
    })
}

// Whether the words right after a range, up to the next clause, state a
// commitment, as in "Wednesdays 6-8pm for choir" or "6-8pm I work". A
// condition such as "if I have to" or "outside of work" does not.
fn commitment_follows(after: &str) -> bool {
    static END: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"[,;.!?\n]|\b(?:and|but|or|so|because|since|while|though|although)\b|({DAY})"
        ))
        .unwrap()
    });
    static DENIED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"\b(?:no|not|never|cannot|{CONTRACTION})\b")).unwrap()
    });
    static STATED: LazyLock<Regex> = LazyLock::new(|| {
        let own = r"(?:(?:my|our|the|a|an)\s+)?";
        Regex::new(&format!(
            concat!(
                r"^\s*\(?\s*(?:(?:for\s+|is\s+)?{own}{COMMITMENT}|for\s+{own}\w+\s+{COMMITMENT}|",
                r"(?:i|we)\s+{ADVERBS}(?:(?:have|need)\s+to\s+)?{COMMITMENT}|",
                r"(?:i|we)\s+{ADVERBS}(?:have|need)\s+to\s+(?:take|attend|go\s+to)\s+",
                r"{own}(?:\w+\s+)?(?:{COMMITMENT}|{SCHOOL_NOUN})|",
                r"(?:i|we)\s+{ADVERBS}have\s+{own}(?:\w+\s+)?(?:{COMMITMENT}|{SCHOOL_NOUN})|",
                r"(?:i['’]?m|i\s+am|we['’]?re)\s+{ADVERBS}(?:{COMMITMENT}|",
                r"at\s+{own}(?:\w+\s+)?(?:{COMMITMENT}|campus|school|office|class)))\b",
            ),
            own = own,
            COMMITMENT = COMMITMENT,
            ADVERBS = ADVERBS,
            SCHOOL_NOUN = SCHOOL_NOUN,
        ))
        .unwrap()
    });
    // "Work permitting" is a condition, a co-op requirement is a course, and
    // "work is canceled" frees the hours.
    static NOT_ON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:\s+(?:permitting|allowing|requirements?|credits?)\b|",
            r"(?:(?:['’]s|\s+(?:is|are|was|were|got|gets|has been|have been))\s+(?:\w+\s+)?",
            r"(?:off|over|done|optional|finished|postponed|cancell?ed)|\s+cancell?ed)\b)",
        ))
        .unwrap()
    });
    let end = END.captures(after);
    // Words before another weekday describe that weekday.
    if end.as_ref().is_some_and(|m| m.get(1).is_some()) {
        return false;
    }
    let words = &after[..end.map_or(after.len(), |m| m.get(0).unwrap().start())];
    let words = without_class_names(&without_asides(words));
    STATED
        .find(&words)
        .is_some_and(|stated| !NOT_ON.is_match(&words[stated.end()..]))
        && !DENIED.is_match(&words)
}

// Reserve timed days before reading whole days off or their strength. Even
// an invalid interval must not turn "no classes on Monday from ..." into a
// full day off or make a separate request for Friday off mandatory.
fn take_blocks(text: &str) -> (String, Vec<DraftBlock>) {
    // "Mondays are free, except 2-4pm" means the same without the comma.
    static PAUSED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)({DAY}\s+(?:(?:are|is)\s+)?{ADVERBS}(?:free|open|off|clear))\s*,\s*({EXCEPT})\b"
        ))
        .unwrap()
    });
    let text = &*PAUSED.replace_all(text, "$1 $2");
    static HEADER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?:\b({OFF_PREFIX})\s+)?({})", day_list())).unwrap()
    });
    static DIRECT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^{DAY_TIME_SEP}(?:(?:in the\s+|at\s+)?({BAND_NAME})\s*,?\s*)?{INTERVAL_PREFIX}({})",
            interval_intro()
        ))
        .unwrap()
    });
    // Reserve hours even with unfamiliar wording after an exclusion. Stop
    // at another clause or weekday, as in "No Fridays, work 6-8pm". An
    // exception can follow a comma.
    static EXCLUDED_HOURS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"{DAY}|[,(]?\s*\b({EXCEPT})\b|[,;.!?\n]|\b(?:and|but|or|so|because|since|while|as|though|although)\b|({})",
            timed()
        ))
        .unwrap()
    });
    static DESCRIBED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^(?:\s*([,:])\s*|\s+)(?:(?:in the\s+|at\s+)?({BAND_NAME})\s*,?\s*)?((?:[^\s,;:.!?()]+\s+){{1,10}}?)({})",
            timed()
        ))
        .unwrap()
    });
    static TIME_FIRST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?:^|[\s(])((?:(?:from|between)\s+)?{CLOCK}\.?\s*(?:{DASH_CLASS}|to|and)\s*{CLOCK})\.?\s+(?:on|every|each)\s+$"
        ))
        .unwrap()
    });
    // A further wish, not another excepted range.
    static NEW_WISH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:no|nothing|avoid|prefer|want|need|please|done|start|finish|end)\b")
            .unwrap()
    });
    static NEW_SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:i|we)\b").unwrap());
    // Only a comma, "and" or "or" between one timed weekday and the next.
    // weekday_clauses can turn that comma into a semicolon.
    static JOINED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:[,;&]\s*)?(?:(?:and|or)\s+)?(?:also\s+)?(?:(?:on|every|each)\s+)?$")
            .unwrap()
    });
    // An exception between a weekday and its hours, as in "I'm free on
    // Mondays except 2-4pm" and "On Mondays no classes except math 2-4pm".
    static EXCEPTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^(.*?)\b{EXCEPT}\b")).unwrap());
    static FREE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^\s*(?:(?:are|is)\s+)?{ADVERBS}(?:free|open|clear)\s*$"
        ))
        .unwrap()
    });
    // "Don't want classes" and "can't take classes" exclude them.
    static CLASSES_DENIED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r"\b(?:not|never|cannot|{})\s+(?:(?:want|like|take|have|attend|do|schedule|",
                r"to|any|my|really|ever)\s+)*{}\s*$",
            ),
            CONTRACTION, CLASS_NOUN
        ))
        .unwrap()
    });
    // "Keep Mondays free" asks for a day off.
    static KEEP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:keep|leave|want|need|prefer|like)\s+(?:my\s+)?$").unwrap()
    });
    static KEPT_FREE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^\s*{ADVERBS}(?:off|free|clear)\s*$")).unwrap());
    static RANGE_ON_DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^{DAY_JOIN}(?:(?:from|between)\s+)?{CLOCK}\.?\s*(?:{DASH_CLASS}|to|and)\s*{CLOCK}\.?\s+(?:on|every|each)\s+{DAY}"
        ))
        .unwrap()
    });
    static ON_DAY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^\.?\s+(?:on|every|each)\s+{DAY}")).unwrap());
    static ON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+(?:on|every|each)\s*$").unwrap());
    static CLAUSE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[,;.!?\n]|\b(?:and|but)\b").unwrap());
    let lower = text.to_ascii_lowercase();
    let mut remaining = String::with_capacity(text.len());
    let mut blocks = Vec::new();
    let mut previous_end = 0;
    let mut at = 0;
    // Where the last weekday's hours ended and what they became, so that a
    // weekday joined by "and" keeps the same meaning. `None` is no block.
    let mut last: Option<(usize, Option<(Activity, String)>)> = None;
    // ASCII lowercasing preserves byte offsets so labels can use the original spelling.
    while let Some(m) = HEADER.captures_at(&lower, at) {
        let header = m.get(0).unwrap();
        let excluded = m.get(1).is_some();
        let tail = &lower[header.end()..];
        at = header.end();
        let previous = last.take().filter(|_| !excluded);
        // "I don't want free Mondays except 2-4pm" asks for nothing.
        if let Some(prefix) = m.get(1) {
            if free_day_denied(&lower[previous_end..prefix.start()]) {
                continue;
            }
        }
        // What the previous weekday's hours became, when only a joining word
        // separates them from this weekday or its hours.
        let carry = |from: usize, end: Option<usize>| {
            let (_, result) = previous.clone().filter(|(end, _)| {
                lower
                    .get(*end..from)
                    .is_some_and(|between| JOINED.is_match(between))
            })?;
            // "Wednesdays 6-8pm for choir" is not open time.
            if result.is_none() && end.is_some_and(|end| commitment_follows(&lower[end..])) {
                return Some(Some((Activity::Commitment, "Blocked time".to_string())));
            }
            Some(result)
        };
        let mut carried = None;
        let mut unreadable = false;
        let mut decided = false;
        let mut from_exception = false;
        let mut prefix_end = header.start();
        let mut words = 0..0;
        let mut band = None;
        let mut kind = if excluded {
            Activity::Exclusion
        } else {
            Activity::Commitment
        };
        let mut label_start = None;
        // "I'm free Mondays 2-4pm" names open hours, not a day off.
        let mut own = m
            .get(1)
            .is_some_and(|prefix| own_time(&lower[previous_end..prefix.end()]));
        let mut open = false;
        let range_start;
        let mut resume = None;
        let time_first = (!excluded)
            .then(|| TIME_FIRST.captures(&lower[previous_end..header.start()]))
            .flatten()
            .and_then(|c| c.get(1));
        if let Some(range) = time_first {
            range_start = previous_end + range.start();
            prefix_end = range_start;
            resume = Some(header.end());
            last = Some((header.end(), None));
            carried = carry(range_start, resume);
        } else if let Some(direct) = DIRECT.captures(tail) {
            band = direct.get(1).map(|b| b.as_str());
            range_start = header.end() + direct.get(2).unwrap().start();
            open = own;
            let end = range_end_at(&lower, range_start);
            last = end.map(|end| (end, None));
            carried = carry(header.start(), end);
        } else if excluded {
            let mut except = None;
            let mut hours = None;
            let mut listed = false;
            for found in EXCLUDED_HOURS.captures_iter(tail) {
                if let Some(word) = found.get(1) {
                    except = Some(word.end());
                    continue;
                }
                // "Except math and family law 2-4pm" lists two classes.
                if except.is_some() && matches!(&found[0], "and" | "or") {
                    listed = true;
                    continue;
                }
                hours = found.get(2);
                break;
            }
            if let (true, Some(except), Some(range)) = (listed, except, hours) {
                let end = range_end_at(tail, range.start()).unwrap_or(range.end());
                if !lists_classes(&tail[except..range.start()]) || ON_DAY.is_match(&tail[end..]) {
                    hours = None;
                }
            }
            let Some(hours) = hours else {
                continue;
            };
            range_start = header.end() + hours.start();
            if let Some(except) = except {
                let read = excepted_list(&tail[except..hours.start()], own);
                unreadable = read.is_none();
                let (read, start) = read.unwrap_or((Activity::Exception, 0));
                kind = read;
                from_exception = true;
                if kind == Activity::Commitment {
                    words = header.end() + except..range_start;
                    label_start = Some(words.start + start);
                }
            }
        } else if let Some(described) = DESCRIBED.captures(tail) {
            let opens = opens_clause(&lower[..header.start()]);
            let filler = described.get(3).unwrap();
            band = described.get(2).map(|b| b.as_str());
            range_start = header.end() + described.get(4).unwrap().start();
            last = range_end_at(&lower, range_start).map(|end| (end, None));
            let separate = described.get(1).is_some_and(|c| c.as_str() == ",") && !opens;
            let kept_free = EXCEPTED
                .captures(filler.as_str())
                .is_some_and(|found| KEPT_FREE.is_match(&found[1]));
            if kept_free && free_day_denied(&lower[previous_end..header.start()]) {
                continue;
            }
            let exception = EXCEPTED.captures(filler.as_str()).and_then(|found| {
                let rule = &found[1];
                let before = &lower[previous_end..header.start()];
                let own = if rule.trim().is_empty() {
                    own_time(&ON.replace(before, ""))
                } else if FREE.is_match(rule) {
                    own_time(&format!("{} {rule}", &lower[previous_end..header.end()]))
                } else {
                    !separate && own_time(rule)
                };
                let excludes = !own
                    && if rule.trim().is_empty() {
                        let before = ON.replace(before, "");
                        let clause = CLAUSE.split(&before).last().unwrap_or_default();
                        CLASSES_DENIED.is_match(clause) && !no_obligation(clause)
                    } else {
                        !separate
                            && (KEPT_FREE.is_match(rule) && KEEP.is_match(before)
                                || matches!(
                                    activity(rule, true, opens),
                                    Some((Activity::Exclusion, _))
                                ))
                    };
                (own || excludes).then(|| (found.get(0).unwrap().end(), own))
            });
            if let Some((except, own_rule)) = exception {
                own = own_rule;
                let read = excepted_list(&filler.as_str()[except..], own);
                unreadable = read.is_none();
                let (read, start) = read.unwrap_or((Activity::Exception, 0));
                kind = read;
                from_exception = true;
                decided = true;
                if kind == Activity::Commitment {
                    words = header.end() + filler.start() + except..range_start;
                    label_start = Some(words.start + start);
                }
            } else {
                if separate {
                    continue;
                }
                let Some((read, start)) = activity(filler.as_str(), true, opens) else {
                    continue;
                };
                kind = read;
                words = header.end() + filler.start()..header.end() + filler.end();
                label_start = Some(words.start + start);
            }
        } else {
            continue;
        }
        let mut label_override = None;
        match carried {
            Some(None) => continue,
            Some(Some((read, label))) => {
                kind = read;
                label_override = Some(label);
            }
            None => {}
        }
        // "I can't work" can precede either "6-8pm on Tuesdays" or
        // "Tuesdays 6-8pm". Read the same clause in both orders.
        if !excluded && words.is_empty() && !decided && label_override.is_none() {
            let before = &lower[previous_end..prefix_end];
            let clause = CLAUSE.find_iter(before).last().map_or(0, |c| c.end());
            let Some((read, start)) = activity(&before[clause..], false, true) else {
                continue;
            };
            kind = read;
            let start = previous_end + clause + start;
            if kind == Activity::Commitment {
                label_start = Some(start);
            } else {
                prefix_end = start;
            }
        }
        if kind == Activity::Exception {
            last = None;
        }
        let range = RANGE.captures(&lower[range_start..]);
        let range_end = range
            .as_ref()
            .map(|r| range_start + r.get(0).unwrap().end());
        if let (Some(range), Some(end)) = (&range, range_end) {
            if bare_hour(&range[2]) && bare_hour(&range[4]) && COUNT.is_match(&lower[end..]) {
                continue;
            }
        }
        let prefix = &text[previous_end..prefix_end];
        remaining.push_str(prefix);
        remaining.push(';');
        if kind == Activity::Commitment {
            remaining.push_str(&text[words.clone()]);
            remaining.push(';');
        }
        // Skip a malformed interval's first word so it cannot be read again.
        previous_end = resume.or(range_end).unwrap_or_else(|| {
            range_start
                + lower[range_start..]
                    .find(char::is_whitespace)
                    .unwrap_or(lower.len() - range_start)
        });
        at = previous_end;
        if open {
            continue;
        }
        let mut hours = vec![read_range(&lower[range_start..], band)];
        if kind == Activity::Exception {
            // Read every excepted range so none of them is blocked.
            while let Some(next) = next_range(&lower, at) {
                let words = next.words.trim();
                if NEW_WISH.is_match(words) {
                    break;
                }
                match excepted(words, false) {
                    Some((Activity::Exception, _)) => {
                        hours.push(read_range(&lower[next.start..], None));
                    }
                    // Keep the ranges already read. Hours named with
                    // unfamiliar words stay blocked, and "dog walking" is
                    // not a wish for time to walk.
                    None if !NEW_SUBJECT.is_match(words) => {
                        at = next.end;
                        break;
                    }
                    _ => break,
                }
                at = next.end;
            }
            if unreadable {
                hours.push(None);
            }
            // "Except 2-4pm and 6-8pm on Tuesdays" offers Tuesday too.
            if RANGE_ON_DAY.is_match(&lower[at..]) {
                last = Some((at, None));
            }
            previous_end = at;
        }
        // An unreadable range leaves the whole request out.
        let Some(mut hours) = hours.into_iter().collect::<Option<Vec<_>>>() else {
            continue;
        };
        if kind == Activity::Exception {
            hours = rest_of_day(hours);
        }
        if blocks.len() + hours.len() > PreferencesDraft::MAX_BLOCKS {
            continue;
        }
        // Keep reading the ranges that follow a commitment or an exclusion
        // after an exception, each with the words that name it.
        let mut more = Vec::new();
        let reads_more = from_exception && kind != Activity::Exception;
        while let Some(next) = reads_more.then(|| next_range(&lower, at)).flatten() {
            let mut name = None;
            if !next.words.trim().is_empty() {
                // "Except work 2-4pm and math 5-6pm" does not block math.
                let offered =
                    !own && matches!(excepted(next.words, false), Some((Activity::Exception, _)));
                match activity(next.words, false, true).filter(|_| !offered) {
                    Some((Activity::Commitment, start)) => {
                        name = label_before(&text[next.words_start + start..next.start]);
                    }
                    Some((Activity::Exclusion, _)) => name = Some("Blocked time".into()),
                    _ => break,
                }
            }
            if blocks.len() + hours.len() + more.len() >= PreferencesDraft::MAX_BLOCKS {
                break;
            }
            if let Some(range) = read_range(&lower[next.start..], None) {
                more.push((name, range));
            }
            at = next.end;
            previous_end = at;
        }
        let label = label_override.unwrap_or_else(|| {
            (kind == Activity::Commitment)
                .then(|| {
                    let end = if words.is_empty() {
                        prefix_end
                    } else {
                        words.end
                    };
                    label_start
                        .and_then(|start| label_before(&text[start..end]))
                        .or_else(|| label_before(prefix.rsplit([',', ';', '.', '\n']).next()?))
                })
                .flatten()
                .unwrap_or_else(|| "Blocked time".into())
        });
        if kind != Activity::Exception {
            last = Some((previous_end, Some((kind, label.clone()))));
        }
        for (start, end) in hours {
            blocks.push(DraftBlock {
                label: label.clone(),
                days: weekdays(&m[2]),
                start: clock_string(start),
                end: clock_string(end),
            });
        }
        for (name, (start, end)) in more {
            blocks.push(DraftBlock {
                label: name.unwrap_or_else(|| label.clone()),
                days: weekdays(&m[2]),
                start: clock_string(start),
                end: clock_string(end),
            });
        }
    }
    remaining.push_str(&text[previous_end..]);
    (remaining, blocks)
}

// Where the range at the start of `text[start..]` ends.
fn range_end_at(text: &str, start: usize) -> Option<usize> {
    RANGE.find(&text[start..]).map(|range| start + range.end())
}

fn has_day(words: &str) -> bool {
    static DAYS: LazyLock<Regex> = LazyLock::new(|| Regex::new(DAY).unwrap());
    DAYS.is_match(words)
}

fn label_before(window: &str) -> Option<String> {
    let skip = [
        "on", "every", "each", "the", "a", "i", "i'm", "i’m", "im", "am", "is", "are", "have",
        "my", "usually", "always",
    ];
    let kept: Vec<&str> = window
        .split_whitespace()
        .rev()
        .take_while(|w| !w.eq_ignore_ascii_case("and"))
        .filter(|w| {
            !skip.contains(&w.to_ascii_lowercase().as_str()) && DraftWeekday::parse(w).is_none()
        })
        .skip_while(|w| {
            ["at", "about", "around", "roughly"].contains(&w.to_ascii_lowercase().as_str())
        })
        .take(4)
        .collect();
    let label = kept.into_iter().rev().collect::<Vec<_>>().join(" ");
    (!label.is_empty()).then_some(label)
}

/// Whether a description can be read by the on-device model. The survey still works either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssistantAvailability {
    Available,
    DeviceNotEligible,
    NotEnabled,
    NotReady,
    UnsupportedLanguage,
    Unavailable,
}

impl AssistantAvailability {
    pub fn is_available(self) -> bool {
        self == Self::Available
    }
    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::DeviceNotEligible => Some("Apple Intelligence isn’t available on this device, but the survey below still works."),
            Self::NotEnabled => Some("Turn on Apple Intelligence in Settings to describe your week in your own words. The survey below works without it."),
            Self::NotReady => Some("Apple Intelligence isn’t ready yet. Try again later; the survey below works in the meantime."),
            Self::UnsupportedLanguage => Some("Apple Intelligence doesn’t support your language yet, but the survey below still works."),
            Self::Unavailable => Some("Apple Intelligence isn’t available right now, but the survey below still works."),
        }
    }
}

/// Why a description could not be turned into survey answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistantFailure {
    Unavailable(AssistantAvailability),
    EmptyDescription,
    DescriptionTooLong,
    Guardrail,
    ContextTooLarge,
    UnsupportedLanguage,
    Busy,
    TimedOut,
    NothingFound,
    Failed(String),
}

impl AssistantFailure {
    pub fn message(&self) -> String {
        match self {
            Self::Unavailable(availability) => availability.note().unwrap_or("Apple Intelligence isn’t available right now.").to_string(),
            Self::EmptyDescription => "Describe the schedule you want first.".into(),
            Self::DescriptionTooLong => "That’s a lot to read at once. Try describing the most important things in a few sentences.".into(),
            Self::Guardrail => "Apple Intelligence couldn’t use that description. Try rephrasing it, or fill in the survey yourself.".into(),
            Self::ContextTooLarge => "That description is too long for Apple Intelligence. Shorten it, or fill in the survey yourself.".into(),
            Self::UnsupportedLanguage => "Apple Intelligence can’t read that language yet. Try English, or fill in the survey yourself.".into(),
            Self::Busy => "Apple Intelligence is busy right now. Try again in a moment.".into(),
            Self::TimedOut => "Apple Intelligence took too long. Try a shorter description, or fill in the survey yourself.".into(),
            Self::NothingFound => "Couldn’t find any schedule wishes in that. Try mentioning times, days or commitments, like “no classes before 10” or “work Tuesdays 1-5”.".into(),
            Self::Failed(_) => "Something went wrong reading that. Try again, or fill in the survey yourself.".into(),
        }
    }
}

#[cfg(test)]
mod tests;
