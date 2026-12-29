//! Deterministic English parsing for schedule preferences. The draft, grounding cues
//! and clock conversion follow ScheduleAssistant.swift. Extraction and language
//! detection use local heuristics and can differ from the on-device model.

use crate::model::*;
use icu_normalizer::ComposingNormalizerBorrowed;
use regex::Regex;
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
            !limit_clauses.is_empty()
                && limit_clauses
                    .iter()
                    .all(|c| has(&soft, c) && !has(&firm, c)),
        );
        let off_clauses: Vec<_> = clauses
            .iter()
            .filter(|c| has(&weekday, c) && has(&off, c))
            .cloned()
            .collect();
        copy.days_off_required = Some(
            off_clauses
                .iter()
                .any(|c| has(&firm, c) || has(&no_classes, c)),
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
    let mut draft = extract(&wishes).grounded(&wishes);
    draft.blocked_times = (!blocks.is_empty()).then_some(blocks);
    if draft.is_empty() {
        return Err(InterpretError::NothingFound);
    }
    Ok(draft)
}

// A denial can precede modifiers or the whole request ("don't ever
// prefer", "don't want a maximum"). It does not carry into a separate wish
// ("don't like mornings so I prefer nights", "not a morning person I prefer").
fn negated(prefix: &str) -> bool {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"[,;.!?\n&]|\b(?:and|or|but|yet|so|because|since|while|though|although)\b",
        ))
        .unwrap()
    });
    // "No Fridays" excludes a day, so a bare "no" does not deny what follows.
    static DENIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:not|never|no (?:way|need|desire|max(?:imum)?|limit)|\w+n['’]t)\b")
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
            r"(?:no|not|(?:don['’]t|do not) want) more than))\s*$",
        ))
        .unwrap()
    });
    // A punctuated qualifier must stand on its own. In "at most 3 classes
    // a day, minimum 4 hours daily" the minimum introduces a new quantity.
    static LOWER_BOUND: LazyLock<Regex> = LazyLock::new(|| {
        let qualifier = concat!(
            r"(?:\+|(?:min(?:imum)?|at (?:a )?minimum|as a minimum|is (?:the|my) minimum|",
            r"at least|or (?:more|higher|greater|above)|and (?:up|above)|plus)\b)",
        );
        let parenthetical = format!(r"(?:[,:-][ \t]*)?\([ \t]*{qualifier}[ \t]*\)");
        let trailing = format!(r"[,:-][ \t]*{qualifier}[ \t]*(?:$|[,;.!?\n]|(?:and|but)\b)");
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
            r"\b(?:(?:(avoid|no|not a|dislike|(?:don['’]t|do not) (?:want|like))",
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
            r"(?x)^(?:please\s+)?(?:i(?:['’]m|\s+am)?\s+)?(?:{pattern})(?:\s+please)?$"
        ))
        .unwrap()
    }

    const WAIT: &str = r"wait[-\s]?lists?";
    const OK: &str = r"(?:ok(?:ay)?|fine|acceptable|allowed)";
    static REJECT: LazyLock<Regex> = LazyLock::new(|| {
        assertion(&format!(
            r"(?:no|avoid|skip|exclude|without
                |(?:never|don['’]t|do\s+not|can['’]t|cannot)\s+(?:want|allow|accept|include)
                |(?:not|never)\s+{OK}\s+with)\s+(?:(?:any|a|the)\s+)?{WAIT}
              | {WAIT}\s+(?:(?:are|is)\s+)?(?:not|never)\s+{OK}"
        ))
    });
    static ACCEPT: LazyLock<Regex> = LazyLock::new(|| {
        assertion(&format!(
            r"(?:
                {WAIT}\s+(?:(?:are|is)\s+)?{OK}
              | (?:{OK}\s+with|allow|accept|include|(?:don['’]t|do\s+not)\s+mind)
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
const DAY_JOIN: &str = r"(?:\s*,\s*(?:and\s+)?|\s+and\s+|\s*&\s*)";
const DAY_TIME_SEP: &str = r"(?:\s+|\s*[,:]\s*)";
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

fn weekday_clauses(text: &str) -> String {
    // Include the subject in "I need my classes to be done by 5". Keep
    // the predicate bounded so "Mondays off and I need ..." stays separate.
    const INTRO: &str = concat!(
        r"(?:(?:(?:i\s+)?(?:really\s+)?(?:need|have|want|prefer|would like)|i['’]d like)\s+",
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
        let interval = format!(r"{DAY_TIME_SEP}{}", interval_intro());
        let first = format!(r"(?:{OFF_PREFIX}|{limit}(?:\.?\s+on)?)\s+{days}");
        // A bare "before" or "after" can qualify the whole list ("no
        // classes on Monday and Tuesday after 5"). A new predicate or a
        // marked weekday heading belongs to the last day alone.
        let heading = format!(r"\s*[,:]\s*{limit}");
        let predicate = format!(r"\s+(?:{INTRO}|(?:no class(?:es)?|nothing)\s+){limit}");
        let command = format!(r"\s+(?:{END_CUE}|no earlier than|start after)\s+{CLOCK}");
        let second =
            format!(r"{DAY}(?:\s+{OFF_SUFFIX}|{interval}|{heading}|{predicate}|{command})");
        Regex::new(&format!(r"(?i)\b({first}){DAY_JOIN}({second})")).unwrap()
    });
    // Survey time limits apply to every day. Remove each weekday-specific
    // limit as a unit, including its firmness cues, before grounding.
    static SCOPED: LazyLock<Regex> = LazyLock::new(|| {
        let days = day_list();
        let limit = LIMIT.as_str();
        let day_first = format!(r"(?:(?:{OFF_PREFIX}|on)\s+)?{days}{DAY_TIME_SEP}{limit}");
        let time_first = format!(r"{limit}(?:\.?\s+on)?\s+{days}");
        Regex::new(&format!(r"(?i)\b(?:{day_first}|{time_first})")).unwrap()
    });
    let clauses = DISTINCT.replace_all(text, "$1; $2");
    SCOPED.replace_all(&clauses, " ").into_owned()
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
    !hour.starts_with('0') && hour.len() <= 2 && !clock.contains(['a', 'p'])
}

fn block_range(from: &str, to: &str) -> Option<(i32, i32)> {
    let mut start = minutes_from_clock(from)?;
    let mut end = minutes_from_clock(to)?;
    if bare_hour(to) && end < start && end < 12 * 60 {
        // Share a leading PM or finish a morning shift in the afternoon.
        // Without either meridiem, use the same daytime window as "9-5pm".
        let daytime = bare_hour(from) && (9 * 60..12 * 60).contains(&start) && end < 6 * 60;
        if from.contains(['a', 'p']) || daytime {
            end += 12 * 60;
        }
    } else if bare_hour(from) && start < 12 * 60 && to.contains('p') {
        // Share PM when it gives an increasing interval (6-8pm). Otherwise
        // allow a morning start for 9-5:30pm or 11-1pm, but reject 8-6pm.
        let afternoon = start + 12 * 60;
        if afternoon < end {
            start = afternoon;
        } else if start < 9 * 60 || end >= 18 * 60 {
            return None;
        }
    }
    (start < end).then_some((start, end))
}

// Reserve timed days before reading whole days off or their strength. Even
// an invalid interval must not turn "no classes on Monday from ..." into a
// full day off or make a separate request for Friday off mandatory.
fn take_blocks(text: &str) -> (String, Vec<DraftBlock>) {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?:\b{OFF_PREFIX}\s+)?({}){DAY_TIME_SEP}({})",
            day_list(),
            interval_intro()
        ))
        .unwrap()
    });
    static RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^(?:(?:from|between)\s+)?({CLOCK})\.?\s*({DASH_CLASS}|to|and)\s*({CLOCK})"
        ))
        .unwrap()
    });
    let lower = text.to_ascii_lowercase();
    let mut remaining = String::with_capacity(text.len());
    let mut blocks = Vec::new();
    let mut previous_end = 0;
    // ASCII lowercasing preserves byte offsets so labels can use the original spelling.
    while let Some(m) = BLOCK.captures_at(&lower, previous_end) {
        let header = m.get(0).unwrap();
        let prefix = &text[previous_end..header.start()];
        remaining.push_str(prefix);
        remaining.push(';');
        previous_end = header.end();
        let intro = m.get(2).unwrap();
        let Some(range) = RANGE.captures(&lower[intro.start()..]) else {
            continue;
        };
        previous_end = intro.start() + range.get(0).unwrap().end();
        if (intro.as_str() == "between") != (&range[2] == "and")
            || blocks.len() == PreferencesDraft::MAX_BLOCKS
            || !ends_clock(&lower[previous_end..])
        {
            continue;
        }
        let Some((start, end)) = block_range(&range[1], &range[3]) else {
            continue;
        };
        blocks.push(DraftBlock {
            label: label_before(
                prefix
                    .rsplit([',', ';', '.', '\n'])
                    .next()
                    .unwrap_or_default(),
            ),
            days: weekdays(&m[1]),
            start: clock_string(start),
            end: clock_string(end),
        });
    }
    remaining.push_str(&text[previous_end..]);
    (remaining, blocks)
}

fn label_before(window: &str) -> String {
    let skip = ["on", "the", "a", "i", "have", "my"];
    let kept: Vec<&str> = window
        .split_whitespace()
        .rev()
        .take_while(|w| !w.eq_ignore_ascii_case("and"))
        .take(4)
        .filter(|w| {
            !skip.contains(&w.to_ascii_lowercase().as_str()) && DraftWeekday::parse(w).is_none()
        })
        .collect();
    let label = kept.into_iter().rev().collect::<Vec<_>>().join(" ");
    if label.is_empty() {
        "Blocked time".into()
    } else {
        label
    }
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
