//! On-device search: course codes beat titles, prefixes match, small typos are tolerated,
//! and every meaningful word has to match. Also searches instructors and descriptions.

use crate::index::{CatalogIndex, CourseStats, InstructorSummary};
use crate::model::*;
use icu_properties::props::{Diacritic, IndicConjunctBreak};
use icu_properties::{CodePointMapData, CodePointSetData};
use std::collections::HashSet;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchSort {
    Relevance,
    CourseNumber,
    Title,
    OpenSeats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionFilter {
    Any,
    InPerson,
    Online,
}

/// Northeastern course-number band. Undergrad is below 5000. Grad is 5000 and up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CourseLevel {
    #[default]
    All,
    Undergrad,
    Grad,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchFilters {
    pub subjects: HashSet<String>,
    pub nupaths: HashSet<NuPath>,
    pub levels: HashSet<i32>,
    pub min_credits: Option<f64>,
    pub max_credits: Option<f64>,
    pub campuses: HashSet<String>,
    pub class_types: HashSet<String>,
    pub honors_only: bool,
    pub open_seats_only: bool,
    /// Keep courses whose loaded details list no prerequisites. Unknown details are left out.
    pub no_prerequisites: bool,
    /// Keep courses whose loaded details list no corequisites. Unknown details are left out.
    pub no_corequisites: bool,
    /// Undergrad, grad, or both. Combines with the other filters.
    pub course_level: CourseLevel,
    pub instruction: InstructionFilter,
    pub allowed_days: Option<DaySet>,
    pub starts_after: Option<i32>,
    pub ends_before: Option<i32>,
}

impl Default for SearchFilters {
    fn default() -> Self {
        Self {
            subjects: HashSet::new(),
            nupaths: HashSet::new(),
            levels: HashSet::new(),
            min_credits: None,
            max_credits: None,
            campuses: HashSet::new(),
            class_types: HashSet::new(),
            honors_only: false,
            open_seats_only: false,
            no_prerequisites: false,
            no_corequisites: false,
            course_level: CourseLevel::All,
            instruction: InstructionFilter::Any,
            allowed_days: None,
            starts_after: None,
            ends_before: None,
        }
    }
}

impl SearchFilters {
    pub fn active_count(&self) -> i32 {
        let mut n = 0;
        if !self.subjects.is_empty() {
            n += 1;
        }
        if !self.nupaths.is_empty() {
            n += 1;
        }
        if !self.levels.is_empty() {
            n += 1;
        }
        if self.min_credits.is_some() || self.max_credits.is_some() {
            n += 1;
        }
        if !self.campuses.is_empty() {
            n += 1;
        }
        if !self.class_types.is_empty() {
            n += 1;
        }
        if self.honors_only {
            n += 1;
        }
        if self.open_seats_only {
            n += 1;
        }
        if self.no_prerequisites {
            n += 1;
        }
        if self.no_corequisites {
            n += 1;
        }
        if self.course_level != CourseLevel::All {
            n += 1;
        }
        if self.instruction != InstructionFilter::Any {
            n += 1;
        }
        if self.allowed_days.is_some() {
            n += 1;
        }
        if self.starts_after.is_some() || self.ends_before.is_some() {
            n += 1;
        }
        n
    }
    pub fn has_section_filters(&self) -> bool {
        !self.campuses.is_empty()
            || !self.class_types.is_empty()
            || self.honors_only
            || self.open_seats_only
            || self.instruction != InstructionFilter::Any
            || self.allowed_days.is_some()
            || self.starts_after.is_some()
            || self.ends_before.is_some()
    }
    pub fn matches_course(&self, course: &Course) -> bool {
        if !self.subjects.is_empty() && !self.subjects.contains(&course.subject) {
            return false;
        }
        if !self.nupaths.is_empty() {
            let attrs: HashSet<&str> = course.attributes.iter().map(|s| s.as_str()).collect();
            if !self.nupaths.iter().all(|p| attrs.contains(p.code())) {
                return false;
            }
        }
        if !self.levels.is_empty() {
            match course.key().level() {
                Some(level) if self.levels.contains(&level) => {}
                _ => return false,
            }
        }
        if let Some(min) = self.min_credits {
            if course.max_credits < min {
                return false;
            }
        }
        if let Some(max) = self.max_credits {
            if course.min_credits > max {
                return false;
            }
        }
        if self.no_prerequisites && !course.has_no_prerequisites() {
            return false;
        }
        if self.no_corequisites && !course.has_no_corequisites() {
            return false;
        }
        if !self.matches_level(course) {
            return false;
        }
        true
    }
    pub fn matches_level(&self, course: &Course) -> bool {
        match self.course_level {
            CourseLevel::All => true,
            CourseLevel::Undergrad => numeric_course_number(&course.number) < 5000,
            CourseLevel::Grad => numeric_course_number(&course.number) >= 5000,
        }
    }
    pub fn matches_section(&self, s: &CourseSection) -> bool {
        if !self.campuses.is_empty() && !self.campuses.contains(&s.campus) {
            return false;
        }
        if !self.class_types.is_empty() && !self.class_types.contains(&s.class_type) {
            return false;
        }
        if self.honors_only && !s.honors {
            return false;
        }
        if self.open_seats_only && !s.is_open() {
            return false;
        }
        match self.instruction {
            InstructionFilter::Any => {}
            InstructionFilter::Online if !s.is_online() => return false,
            InstructionFilter::InPerson if s.is_online() => return false,
            _ => {}
        }
        if self.allowed_days.is_none() && self.starts_after.is_none() && self.ends_before.is_none()
        {
            return true;
        }
        s.iter_weekly_meetings().all(|m| {
            self.allowed_days.is_none_or(|days| m.days.is_subset(days))
                && self
                    .starts_after
                    .is_none_or(|after| m.start.unwrap_or(0) >= after)
                && self
                    .ends_before
                    .is_none_or(|before| m.end.unwrap_or(0) <= before)
        })
    }
}

#[derive(Clone, Debug)]
pub struct SearchQuery {
    pub text: String,
    pub filters: SearchFilters,
    pub sort: SearchSort,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            filters: SearchFilters::default(),
            sort: SearchSort::Relevance,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    pub course: Course,
    pub stats: CourseStats,
    pub score: f64,
    pub match_note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResponse {
    pub results: Vec<SearchResult>,
    pub crn_match: Option<CourseSection>,
    pub instructors: Vec<InstructorSummary>,
    pub subjects: Vec<Subject>,
}

#[derive(Clone, Debug)]
pub struct SearchDocument {
    pub key: CourseKey,
    pub subject_lower: String,
    pub number_lower: String,
    pub title_normalized: String,
    pub title_words: Vec<String>,
    pub subject_words: Vec<String>,
    pub instructor_words: Vec<String>,
    pub instructor_names: Vec<String>,
    pub description_words: HashSet<String>,
    pub topic_words: Vec<String>,
    pub nupath_shorts: HashSet<String>,
}

impl SearchDocument {
    pub fn build(
        course: &Course,
        subject_name: &str,
        instructor_names: &[String],
        section_titles: &[String],
    ) -> Self {
        Self::from_titles(
            course.key(),
            course,
            subject_name,
            instructor_names,
            section_titles.iter().map(String::as_str),
        )
    }

    pub(crate) fn from_titles<'a>(
        key: CourseKey,
        course: &Course,
        subject_name: &str,
        instructor_names: &[String],
        section_titles: impl Iterator<Item = &'a str>,
    ) -> Self {
        let title_normalized = normalize(&course.title);
        Self {
            key,
            subject_lower: course.subject.to_lowercase(),
            number_lower: course.number.to_lowercase(),
            title_words: title_normalized
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            title_normalized,
            subject_words: words(subject_name),
            instructor_names: instructor_names.to_vec(),
            instructor_words: instructor_names.iter().flat_map(|n| words(n)).collect(),
            description_words: normalize(&course.description)
                .split_whitespace()
                .filter(|w| w.graphemes(true).nth(2).is_some())
                .map(str::to_owned)
                .collect(),
            topic_words: section_titles.flat_map(words).collect(),
            nupath_shorts: course
                .nupaths()
                .into_iter()
                .map(|p| p.short().to_ascii_lowercase())
                .collect(),
        }
    }
}

pub fn normalize(s: &str) -> String {
    let folded = if s.is_ascii() {
        s.to_ascii_lowercase()
    } else {
        // Decompose accents before filtering, then recompose scripts such as Hangul.
        let folded = icu_casemap::CaseMapper::new().fold_string(s);
        let nfd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
        let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
        let accents = CodePointSetData::new::<Diacritic>();
        let conjuncts = CodePointMapData::<IndicConjunctBreak>::new();
        let letters = nfd.normalize_iter(folded.chars()).filter(|&ch| {
            // A virama can join consonants into one grapheme, as in ज्ञ.
            !accents.contains(ch)
                || ch.is_alphanumeric()
                || conjuncts.get(ch) == IndicConjunctBreak::Linker
        });
        nfc.normalize_iter(letters).collect()
    };
    let mut out = String::with_capacity(folded.len());
    let mut last_space = true;
    for ch in folded.graphemes(true) {
        if ch.starts_with(char::is_alphanumeric) {
            out.push_str(ch);
            last_space = false;
        } else if ch == "&" {
            if !last_space {
                out.push(' ');
            }
            out.push_str("and ");
            last_space = true;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

const STOP: &[&str] = &[
    "and",
    "of",
    "the",
    "to",
    "in",
    "for",
    "a",
    "an",
    "with",
    "on",
    "at",
    "intro",
    "introduction",
];

fn alias(word: &str) -> Option<&'static str> {
    Some(match word {
        "orgo" | "ochem" => "organic chemistry",
        "linalg" => "linear algebra",
        "diffeq" | "diffeqs" => "differential equations",
        "stats" | "stat" => "statistics",
        "econ" => "economics",
        "psych" => "psychology",
        "chem" => "chemistry",
        "ml" => "machine learning",
        "ai" => "artificial intelligence",
        "hci" => "human computer interaction",
        "ood" => "object oriented",
        "algo" | "algos" => "algorithms",
        "swe" => "software engineering",
        "nlp" => "natural language processing",
        "db" | "dbs" => "databases",
        "fundies" => "program design",
        "compsci" => "computer science",
        "cs1" => "program design implementation 1",
        "calc" => "calculus",
        "bio" => "biology",
        "phys" => "physics",
        "intl" => "international",
        "mgmt" => "management",
        "acct" => "accounting",
        "mktg" => "marketing",
        "philo" => "philosophy",
        "poli" => "political",
        "polisci" => "political science",
        "comm" | "comms" => "communication",
        _ => return None,
    })
}

pub fn expand_aliases(normalized: &str, subjects: &HashSet<String>) -> String {
    expand_aliases_with(normalized, |code| subjects.contains(code))
}

fn expand_aliases_with(normalized: &str, is_subject: impl Fn(&str) -> bool) -> String {
    let mut expanded = String::with_capacity(normalized.len());
    for word in normalized.split_whitespace() {
        if !expanded.is_empty() {
            expanded.push(' ');
        }
        let replacement = alias(word).filter(|_| !is_subject(&word.to_uppercase()));
        expanded.push_str(replacement.unwrap_or(word));
    }
    expanded
}

// Swift String counts extended grapheme clusters, including a letter's vowel signs.
fn grapheme_count(text: &str) -> usize {
    text.graphemes(true).count()
}

fn all_numbers(text: &str) -> bool {
    text.graphemes(true)
        .all(|ch| ch.starts_with(char::is_numeric))
}

fn is_boundary(text: &str, offset: usize) -> bool {
    GraphemeCursor::new(offset, text.len(), true).is_boundary(text, 0) == Ok(true)
}

fn has_prefix(text: &str, prefix: &str) -> bool {
    text.starts_with(prefix) && is_boundary(text, prefix.len())
}

fn contains_phrase(text: &str, phrase: &str) -> bool {
    text.match_indices(phrase).any(|(start, _)| {
        let end = start + phrase.len();
        is_boundary(text, start) && is_boundary(text, end)
    })
}

pub fn words(s: &str) -> Vec<String> {
    normalize(s)
        .split_whitespace()
        .map(|s| s.to_string())
        .collect()
}

pub fn edit_distance(a: &str, b: &str, limit: usize) -> usize {
    let a: Vec<_> = a.graphemes(true).collect();
    let b: Vec<_> = b.graphemes(true).collect();
    grapheme_distance(&a, &b, limit, &mut Vec::new())
}

fn grapheme_distance(a: &[&str], b: &[&str], limit: usize, rows: &mut Vec<usize>) -> usize {
    if a.is_empty() || b.is_empty() {
        return a.len().max(b.len());
    }
    if a.len().abs_diff(b.len()) > limit {
        return limit + 1;
    }
    rows.resize(2 * (b.len() + 1), 0);
    let (mut prev, mut curr) = rows.split_at_mut(b.len() + 1);
    for (i, value) in prev.iter_mut().enumerate() {
        *value = i;
    }
    for i in 1..=a.len() {
        curr[0] = i;
        let mut row_min = curr[0];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
            row_min = row_min.min(curr[j]);
        }
        if row_min > limit {
            return limit + 1;
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

pub fn search(query: &SearchQuery, index: &CatalogIndex) -> SearchResponse {
    let mut response = SearchResponse::default();
    let text = query.text.trim();
    let filters = &query.filters;
    let filter_sections = filters.has_section_filters();
    let matching_stats = |course: &Course, key: &CourseKey| {
        if !filters.matches_course(course) {
            return None;
        }
        if !filter_sections {
            return Some(index.stats_for(key));
        }
        let sections = index.sections_by_course.get(key)?;
        let stats = stats_from(sections.iter().filter(|s| filters.matches_section(s)));
        (stats.section_count > 0).then_some(stats)
    };
    if grapheme_count(text) == 5 && all_numbers(text) {
        response.crn_match = index.section_crn(text).cloned();
    }
    if text.is_empty() {
        let mut scored = vec![];
        for course in &index.courses {
            if let Some(stats) = matching_stats(course, &course.key()) {
                scored.push(SearchResult {
                    course: course.clone(),
                    stats,
                    score: 0.0,
                    match_note: None,
                });
            }
        }
        let sort = if query.sort == SearchSort::Relevance {
            SearchSort::CourseNumber
        } else {
            query.sort
        };
        response.results = sort_results(scored, sort);
        return response;
    }
    let raw = normalize(text);
    let normalized = expand_aliases_with(&raw, |code| index.subjects_by_code.contains_key(code));
    if normalized.is_empty() {
        return response;
    }
    let allow_subject_prefix = grapheme_count(&raw) >= 4;
    response.subjects = index
        .active_subjects
        .iter()
        .filter(|subject| {
            let name = normalize(&subject.name);
            subject.code.to_lowercase() == raw
                || name == raw
                || name == normalized
                || (allow_subject_prefix && has_prefix(&name, &raw))
        })
        .cloned()
        .collect();
    let raw_tokens: Vec<_> = raw.split_whitespace().collect();
    if raw_tokens.iter().all(|t| grapheme_count(t) >= 2)
        && !raw_tokens.iter().all(|t| all_numbers(t))
    {
        response.instructors = index
            .instructors
            .iter()
            .filter(|ins| {
                let name = normalize(&ins.display_name);
                raw_tokens
                    .iter()
                    .all(|t| name.split_whitespace().any(|w| has_prefix(w, t)))
            })
            .take(8)
            .cloned()
            .collect();
    }
    let code = parse_course_code(&raw, &index.subjects_by_code);
    let tokens = QueryTokens::new(&normalized);
    let mut fuzzy = FuzzyScratch::default();
    let mut scored = vec![];
    for doc in &index.documents {
        let Some(course) = index.course(&doc.key) else {
            continue;
        };
        let (score, note) = if let Some((subject, number)) = &code {
            if &doc.subject_lower != subject {
                continue;
            }
            if number.is_empty() {
                (600.0 - doc.key.numeric_value() as f64 / 100.0, None)
            } else if &doc.number_lower == number {
                (2000.0, None)
            } else if has_prefix(&doc.number_lower, number) {
                (
                    1200.0 - (grapheme_count(&doc.number_lower) - grapheme_count(number)) as f64,
                    None,
                )
            } else {
                continue;
            }
        } else if let Some(m) = score_tokens(&tokens, doc, &mut fuzzy) {
            m
        } else {
            continue;
        };
        let Some(stats) = matching_stats(course, &doc.key) else {
            continue;
        };
        scored.push(SearchResult {
            course: course.clone(),
            stats,
            score,
            match_note: note,
        });
    }
    response.results = sort_results(scored, query.sort);
    response
}

fn parse_course_code(
    normalized: &str,
    subjects: &std::collections::BTreeMap<String, Subject>,
) -> Option<(String, String)> {
    let compact = normalized.replace(' ', "");
    let letters: String = compact
        .graphemes(true)
        .take_while(|ch| ch.starts_with(char::is_alphabetic))
        .collect();
    let rest = &compact[letters.len()..];
    if !(2..=5).contains(&grapheme_count(&letters))
        || !subjects.contains_key(&letters.to_uppercase())
    {
        return None;
    }
    if grapheme_count(rest) > 4
        || !rest
            .graphemes(true)
            .all(|ch| ch.starts_with(char::is_alphanumeric))
    {
        return None;
    }
    if rest.is_empty() {
        return if normalized == letters {
            Some((letters, String::new()))
        } else {
            None
        };
    }
    if !rest.starts_with(char::is_numeric) {
        return None;
    }
    Some((letters, rest.to_string()))
}

struct QueryToken<'a> {
    text: &'a str,
    graphemes: Vec<&'a str>,
    numeric: bool,
}

struct QueryTokens<'a> {
    phrase: &'a str,
    allow_substring: bool,
    used: Vec<QueryToken<'a>>,
    title_threshold: usize,
    wants_intro: bool,
}

impl<'a> QueryTokens<'a> {
    fn new(phrase: &'a str) -> Self {
        let mut words: Vec<_> = phrase.split_whitespace().collect();
        let wants_intro = words
            .iter()
            .any(|w| matches!(*w, "intro" | "introduction" | "introductory"));
        let meaningful = words.iter().filter(|w| !STOP.contains(w)).count();
        if meaningful > 0 {
            words.retain(|w| !STOP.contains(w));
        }
        let used = words
            .into_iter()
            .map(|text| QueryToken {
                text,
                graphemes: text.graphemes(true).collect(),
                numeric: all_numbers(text),
            })
            .collect();
        Self {
            phrase,
            allow_substring: grapheme_count(phrase) >= 4,
            used,
            title_threshold: meaningful.max(1),
            wants_intro,
        }
    }
}

// Reuse both buffers across title words and documents in one search.
#[derive(Default)]
struct FuzzyScratch<'a> {
    word: Vec<&'a str>,
    rows: Vec<usize>,
}

impl<'a> FuzzyScratch<'a> {
    fn matches(&mut self, text: &'a str, query: &[&str]) -> bool {
        self.word.clear();
        self.word.extend(text.graphemes(true));
        let limit = if query.len() >= 7 { 2 } else { 1 };
        grapheme_distance(&self.word, query, limit, &mut self.rows) <= limit
            || (self.word.len() > query.len()
                && grapheme_distance(&self.word[..query.len()], query, 1, &mut self.rows) <= 1)
    }
}

fn score_tokens<'a>(
    tokens: &QueryTokens<'_>,
    doc: &'a SearchDocument,
    fuzzy: &mut FuzzyScratch<'a>,
) -> Option<(f64, Option<String>)> {
    let phrase = tokens.phrase;
    let mut total = 0.0;
    let mut title_hits = 0;
    let mut note = None;
    for query in &tokens.used {
        let token = query.text;
        let token_len = query.graphemes.len();
        let mut best = 0.0f64;
        let mut best_note = None;
        if token == doc.subject_lower {
            best = best.max(50.0);
        }
        if token == doc.number_lower {
            best = best.max(60.0);
        } else if query.numeric && has_prefix(&doc.number_lower, token) {
            best = best.max(30.0);
        }
        if doc.title_words.iter().any(|w| w == token) {
            best = best.max(40.0);
            title_hits += 1;
        } else if token_len >= 2 && doc.title_words.iter().any(|w| has_prefix(w, token)) {
            best = best.max(28.0);
            title_hits += 1;
        }
        if doc.subject_words.iter().any(|w| has_prefix(w, token)) {
            best = best.max(if token_len >= 3 { 20.0 } else { 8.0 });
        }
        if doc.nupath_shorts.contains(token) {
            best = best.max(15.0);
        }
        if best == 0.0 && token_len >= 2 && doc.topic_words.iter().any(|w| has_prefix(w, token)) {
            best = 24.0;
            best_note = Some("Topic match".to_string());
        }
        if best == 0.0
            && token_len >= 2
            && doc.instructor_words.iter().any(|w| has_prefix(w, token))
        {
            best = 22.0;
            if let Some(name) = doc
                .instructor_names
                .iter()
                .find(|n| words(n).iter().any(|w| has_prefix(w, token)))
            {
                best_note = Some(format!("Taught by {name}"));
            }
        }
        if best == 0.0
            && token_len >= 3
            && (doc.description_words.contains(token)
                || (token_len >= 5 && doc.description_words.iter().any(|w| has_prefix(w, token))))
        {
            best = 6.0;
            best_note = Some(format!("Description mentions “{token}”"));
        }
        if best == 0.0
            && token_len >= 4
            && doc
                .title_words
                .iter()
                .any(|w| fuzzy.matches(w, &query.graphemes))
        {
            best = 12.0;
            title_hits += 1;
        }
        if best == 0.0 {
            return None;
        }
        total += best;
        if note.is_none() {
            note = best_note;
        }
    }
    if doc.title_normalized == phrase {
        total += 150.0;
    } else if has_prefix(&doc.title_normalized, phrase) {
        total += 80.0;
    } else if tokens.allow_substring && contains_phrase(&doc.title_normalized, phrase) {
        total += 50.0;
    }
    if title_hits >= tokens.title_threshold {
        total += 25.0;
        note = None;
    }
    if tokens.wants_intro {
        if let Some(level) = doc.key.level() {
            total += if level == 1 {
                15.0
            } else if level == 2 {
                6.0
            } else {
                0.0
            };
        }
    }
    total -= doc.key.numeric_value() as f64 / 10_000.0;
    Some((total, note))
}

pub fn sort_results(mut results: Vec<SearchResult>, sort: SearchSort) -> Vec<SearchResult> {
    let by_code = |a: &SearchResult, b: &SearchResult| {
        compare_course_codes(
            (&a.course.subject, &a.course.number),
            (&b.course.subject, &b.course.number),
        )
    };
    match sort {
        SearchSort::Relevance => results.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| by_code(a, b))
        }),
        SearchSort::CourseNumber => results.sort_by(by_code),
        SearchSort::Title => {
            results.sort_by(|a, b| crate::model::natural_cmp(&a.course.title, &b.course.title))
        }
        SearchSort::OpenSeats => results.sort_by(|a, b| {
            b.stats
                .seats_remaining
                .cmp(&a.stats.seats_remaining)
                .then_with(|| by_code(a, b))
        }),
    }
    results
}

pub fn make_stats(sections: &[CourseSection]) -> CourseStats {
    stats_from(sections.iter())
}

fn stats_from<'a>(sections: impl Iterator<Item = &'a CourseSection>) -> CourseStats {
    let mut stats = CourseStats::default();
    let mut names = Vec::new();
    for s in sections {
        stats.section_count += 1;
        if s.is_open() {
            stats.open_section_count += 1;
        }
        stats.seats_remaining += s.open_seats();
        stats.seat_capacity += s.seat_capacity.max(0);
        if s.waitlist_remaining > 0 {
            stats.waitlist_open_count += 1;
        }
        if !s.campus.is_empty() {
            stats.campuses.insert(s.campus.clone());
        }
        if !s.class_type.is_empty() {
            stats.class_types.insert(s.class_type.clone());
        }
        if s.honors {
            stats.has_honors = true;
        }
        if s.is_online() {
            stats.has_online = true;
        } else {
            stats.has_in_person = true;
        }
        stats.meeting_days = stats.meeting_days.union(s.meeting_days());
        if let Some(instructors) = &s.instructors {
            // Preserve catalog order within each group, with primary instructors first.
            for i in instructors
                .iter()
                .filter(|i| i.primary)
                .chain(instructors.iter().filter(|i| !i.primary))
            {
                let name = i.display_name();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    stats.instructor_names = names;
    stats
}

/// Meeting-day presets (`SearchDayPreset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchDayPreset {
    Any,
    NoFridays,
    Mwr,
    Tf,
    Mr,
    Wf,
    Custom,
}

impl SearchDayPreset {
    pub const ALL: [Self; 7] = [
        Self::Any,
        Self::NoFridays,
        Self::Mwr,
        Self::Tf,
        Self::Mr,
        Self::Wf,
        Self::Custom,
    ];

    pub fn days(self) -> Option<DaySet> {
        Some(match self {
            Self::Any | Self::Custom => return None,
            Self::NoFridays => DaySet::from_indices([1, 2, 3, 4]),
            Self::Mwr => DaySet::from_indices([1, 3, 4]),
            Self::Tf => DaySet::from_indices([2, 5]),
            Self::Mr => DaySet::from_indices([1, 4]),
            Self::Wf => DaySet::from_indices([3, 5]),
        })
    }

    pub fn chip_title(self) -> &'static str {
        match self {
            Self::Any => "Days",
            Self::NoFridays => "No Fridays",
            Self::Mwr => "MWR only",
            Self::Tf => "TF only",
            Self::Mr => "MR only",
            Self::Wf => "WF only",
            Self::Custom => "Custom days",
        }
    }

    pub fn matching(days: Option<DaySet>) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| *preset != Self::Custom && preset.days() == days)
    }

    pub fn selection(days: Option<DaySet>) -> Self {
        Self::matching(days).unwrap_or(Self::Custom)
    }
}

pub fn filter_days_title(days: Option<DaySet>) -> String {
    let Some(days) = days else {
        return "Days".into();
    };
    if let Some(preset) = SearchDayPreset::matching(Some(days)) {
        return preset.chip_title().into();
    }
    if days.is_empty() {
        "No set days".into()
    } else {
        format!("{} only", days.compact_label())
    }
}

pub fn filter_subjects_title(subjects: &HashSet<String>) -> String {
    match subjects.len() {
        0 => "Subject".into(),
        1 => subjects
            .iter()
            .next()
            .cloned()
            .unwrap_or_else(|| "Subject".into()),
        n => format!("{n} subjects"),
    }
}

pub fn filter_nupaths_title(nupaths: &HashSet<NuPath>) -> String {
    match nupaths.len() {
        0 => "NUpath".into(),
        1 | 2 => NuPath::ALL
            .into_iter()
            .filter(|path| nupaths.contains(path))
            .map(|path| path.short())
            .collect::<Vec<_>>()
            .join(", "),
        n => format!("NUpath · {n}"),
    }
}

pub fn filter_level_title(level: i32) -> String {
    if level == 0 {
        "Under 1000".into()
    } else {
        format!("{level}000")
    }
}

/// Minutes after midnight, clamped to the day (`SearchTimeOfDay`).
pub fn date_from_minutes(minutes: i32) -> i32 {
    minutes.clamp(0, 24 * 60 - 1)
}

pub fn minutes_from_date(minutes: i32) -> i32 {
    minutes
}

/// Preset searches on the catalog home screen (`HomeQuickSearch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeQuickSearch {
    OpenSeats,
    Honors,
    Online,
    NoFridays,
    FirstYear,
}

impl HomeQuickSearch {
    pub const ALL: [Self; 5] = [
        Self::OpenSeats,
        Self::Honors,
        Self::Online,
        Self::NoFridays,
        Self::FirstYear,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::OpenSeats => "Open seats",
            Self::Honors => "Honors",
            Self::Online => "Online",
            Self::NoFridays => "No Friday classes",
            Self::FirstYear => "1000-level",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::OpenSeats => "chair",
            Self::Honors => "star",
            Self::Online => "laptopcomputer",
            Self::NoFridays => "calendar.badge.minus",
            Self::FirstYear => "1.circle",
        }
    }

    pub fn filters(self) -> SearchFilters {
        let mut filters = SearchFilters::default();
        match self {
            Self::OpenSeats => filters.open_seats_only = true,
            Self::Honors => filters.honors_only = true,
            Self::Online => filters.instruction = InstructionFilter::Online,
            Self::NoFridays => filters.allowed_days = Some(DaySet::from_indices([1, 2, 3, 4])),
            Self::FirstYear => {
                filters.levels.insert(1);
            }
        }
        filters
    }
}

pub fn browse_summary_text(
    shown: i32,
    total: i32,
    open: i32,
    open_only: bool,
    noun: &str,
) -> String {
    let plural = |count: i32| {
        if count == 1 {
            noun.to_string()
        } else {
            format!("{noun}s")
        }
    };
    let mut text = if shown == total {
        format!("{total} {}", plural(total))
    } else {
        format!("{shown} of {total} {}", plural(total))
    };
    if open > 0 && !open_only {
        text.push_str(&format!(" · {open} with open seats"));
    }
    text
}

pub fn browse_level_title(level: i32) -> String {
    if level == 0 {
        "Under 1000".into()
    } else {
        format!("{level}000-level")
    }
}

pub fn browse_level_noun(level: i32) -> String {
    if level == 0 {
        "courses under 1000".into()
    } else {
        format!("{level}000-level courses")
    }
}

pub fn course_count_by_subject(index: &CatalogIndex) -> std::collections::HashMap<String, i32> {
    let mut counts = std::collections::HashMap::new();
    for course in &index.courses {
        *counts.entry(course.subject.clone()).or_default() += 1;
    }
    counts
}

pub fn popular_subjects(index: &CatalogIndex, limit: usize) -> Vec<Subject> {
    let counts = course_count_by_subject(index);
    let mut subjects = index.active_subjects.clone();
    subjects.sort_by(|left, right| {
        let left_count = counts.get(&left.code).copied().unwrap_or(0);
        let right_count = counts.get(&right.code).copied().unwrap_or(0);
        right_count
            .cmp(&left_count)
            .then(left.code.cmp(&right.code))
    });
    subjects.truncate(limit);
    subjects
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchExample {
    pub title: String,
    pub caption: String,
    pub symbol: String,
}

pub fn search_examples(index: &CatalogIndex) -> Vec<SearchExample> {
    let mut result = Vec::new();
    let preferred = ["CS 3000", "CS 2500", "MATH 1341", "ENGW 1111", "PHYS 1151"];
    let example_key = preferred
        .iter()
        .filter_map(|code| CourseKey::parse(code))
        .find(|key| index.course(key).is_some())
        .or_else(|| index.courses.first().map(|course| course.key()));
    if let Some(key) = &example_key {
        result.push(SearchExample {
            title: key.to_string(),
            caption: "Course code".into(),
            symbol: "book.closed".into(),
        });
    }
    let topics = [
        "machine learning",
        "data structures",
        "calculus",
        "psychology",
        "writing",
    ];
    if let Some(topic) = topics.iter().find(|topic| {
        index
            .documents
            .iter()
            .any(|doc| doc.title_normalized.contains(*topic))
    }) {
        result.push(SearchExample {
            title: (*topic).to_string(),
            caption: "Topic or title".into(),
            symbol: "lightbulb".into(),
        });
    }
    let crn = example_key
        .as_ref()
        .and_then(|key| {
            index
                .sections_for(key)
                .first()
                .map(|section| section.crn.clone())
        })
        .or_else(|| {
            index
                .catalog
                .sections
                .first()
                .map(|section| section.crn.clone())
        });
    if let Some(crn) = crn {
        result.push(SearchExample {
            title: crn,
            caption: "CRN".into(),
            symbol: "number".into(),
        });
    }
    let teacher = example_key.as_ref().and_then(|key| {
        index.sections_for(key).into_iter().find_map(|section| {
            let list = section.instructors?;
            let instructor = list
                .iter()
                .find(|item| item.primary)
                .or_else(|| list.first())?;
            index
                .instructors
                .iter()
                .find(|summary| summary.name == instructor.name)
                .cloned()
        })
    });
    let professor = teacher.or_else(|| {
        index
            .instructors
            .iter()
            .max_by_key(|summary| summary.course_keys.len())
            .cloned()
    });
    if let Some(professor) = professor {
        result.push(SearchExample {
            title: professor.display_name,
            caption: "Professor".into(),
            symbol: "person.crop.circle".into(),
        });
    }
    result
}

#[cfg(test)]
mod tests;
