//! Banner HTML parsers and a small client for nubanner.neu.edu.
//!
//! Portions derived from SearchNEU (AGPL-3.0), packages/scraper.

use crate::catalog::{self, BannerMeetingFaculty, BannerSection};
use crate::course_page::{MissingCoursePage, Section};
use crate::html::{plain_text, table_rows};
use crate::model::*;
use regex::Regex;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct SubjectLookup {
    by_name: HashMap<String, String>,
}

impl SubjectLookup {
    pub fn new(subjects: &[Subject]) -> Self {
        let mut by_name = HashMap::new();
        for s in subjects {
            by_name.insert(s.name.to_ascii_lowercase(), s.code.clone());
            by_name.insert(s.code.to_ascii_lowercase(), s.code.clone());
        }
        Self { by_name }
    }
    pub fn code(&self, name: &str) -> String {
        let trimmed = name.trim();
        if let Some(code) = self.by_name.get(&trimmed.to_ascii_lowercase()) {
            return code.clone();
        }
        if let Some(m) = Regex::new(r"\s+-\s+[A-Z]{2,5}$").unwrap().find(trimmed) {
            let base = trimmed[..m.start()].to_ascii_lowercase();
            if let Some(code) = self.by_name.get(&base) {
                return code.clone();
            }
        }
        trimmed.to_string()
    }
}

struct Node {
    is_and: bool,
    items: Vec<Item>,
}
enum Item {
    Leaf(Requisite),
    Node(usize),
}

pub fn prerequisites(html: &str, subjects: &SubjectLookup) -> Option<Requisite> {
    let rows = table_rows(html)?;
    if rows.is_empty() {
        return None;
    }
    let mut nodes = vec![Node {
        is_and: false,
        items: vec![],
    }];
    let mut stack = vec![0usize];
    for cells in rows {
        if cells.len() < 6 {
            continue;
        }
        let cell = |i: usize| {
            cells
                .get(i)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let and_or = cell(0).to_ascii_lowercase();
        let current = *stack.last().unwrap();
        if and_or == "and" {
            nodes[current].is_and = true;
        } else if and_or == "or" {
            nodes[current].is_and = false;
        }
        if !cell(1).is_empty() {
            nodes.push(Node {
                is_and: false,
                items: vec![],
            });
            let child = nodes.len() - 1;
            nodes[current].items.push(Item::Node(child));
            stack.push(child);
        }
        let current = *stack.last().unwrap();
        if !cell(2).is_empty() {
            let score = cell(3).parse().ok();
            nodes[current].items.push(Item::Leaf(Requisite::Test {
                name: cell(2),
                score,
            }));
        }
        if !cell(4).is_empty() && !cell(5).is_empty() {
            let key = CourseKey {
                subject: subjects.code(&cell(4)),
                number: cell(5),
            };
            nodes[current]
                .items
                .push(Item::Leaf(Requisite::Course(key)));
        }
        if !cell(8).is_empty() && stack.len() > 1 {
            stack.pop();
        }
    }
    build(&nodes, 0)?.simplified()
}

fn build(nodes: &[Node], index: usize) -> Option<Requisite> {
    let node = &nodes[index];
    let built: Vec<Requisite> = node
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Leaf(r) => Some(r.clone()),
            Item::Node(i) => build(nodes, *i),
        })
        .collect();
    if built.is_empty() {
        None
    } else if node.is_and {
        Some(Requisite::And(built))
    } else {
        Some(Requisite::Or(built))
    }
}

pub fn corequisites(html: &str, subjects: &SubjectLookup) -> Option<Requisite> {
    let rows = table_rows(html)?;
    let items: Vec<Requisite> = rows
        .into_iter()
        .filter_map(|cells| {
            let (subject, number) = if cells.len() == 3 {
                (cells[0].clone(), cells[1].clone())
            } else if cells.len() >= 4 {
                (cells[1].clone(), cells[2].clone())
            } else {
                return None;
            };
            if subject.trim().is_empty() || number.trim().is_empty() {
                return None;
            }
            Some(Requisite::Course(CourseKey {
                subject: subjects.code(subject.trim()),
                number: number.trim().to_string(),
            }))
        })
        .collect();
    match items.len() {
        0 => None,
        1 => Some(items.into_iter().next().unwrap()),
        _ => Some(Requisite::And(items)),
    }
}

/// Headings such as "Must be enrolled in one of the following Levels:" and the values under them.
/// `None` when the HTML is not a restrictions page, so a failed response stays unknown.
pub fn enrollment_restrictions(html: &str) -> Option<Vec<EnrollmentRestriction>> {
    // Banner also separates headings and list items with block tags.
    let breaks = Regex::new(r"(?i)<(?:br\b[^>]*|/(?:div|li|tr|h[1-6]))>").unwrap();
    let text = plain_text(&breaks.replace_all(html, "\n"));
    if text.trim().is_empty() {
        // Banner can return just the restrictions container, without a notice.
        // A blank response or an unrelated page must still leave the cache alone.
        let container = Regex::new(
            r#"(?is)^<section\b[^>]*\saria-labelledby\s*=\s*(?:"restrictions"|'restrictions')[^>]*>.*</section\s*>$"#,
        )
        .unwrap();
        return container.is_match(html.trim()).then(Vec::new);
    }
    let lowered = text.to_ascii_lowercase();
    if !lowered.contains("enrolled in one of the following")
        && !lowered.contains("not all restrictions")
        && !lowered.contains("no restrictions")
        && !lowered.contains("no restriction")
    {
        return None;
    }
    let heading =
        Regex::new(r"(?i)^(must|cannot) be enrolled in one of the following ([^:]+):?\s*$")
            .unwrap();
    let mut restrictions = Vec::new();
    let mut current: Option<EnrollmentRestriction> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = heading.captures(line) {
            if let Some(done) = current.take() {
                if !done.values.is_empty() {
                    restrictions.push(done);
                }
            }
            let kind = if caps[1].eq_ignore_ascii_case("must") {
                RestrictionKind::Must
            } else {
                RestrictionKind::Cannot
            };
            current = Some(EnrollmentRestriction {
                kind,
                category: caps[2].trim().to_string(),
                values: Vec::new(),
            });
            continue;
        }
        if let Some(restriction) = current.as_mut() {
            restriction.values.push(line.to_string());
        }
    }
    if let Some(done) = current {
        if !done.values.is_empty() {
            restrictions.push(done);
        }
    }
    Some(restrictions)
}

pub fn description(html: &str) -> String {
    let text = plain_text(html).trim().to_string();
    let lowered = text.to_ascii_lowercase();
    if lowered.starts_with("no course description")
        || lowered.starts_with("no description")
        || lowered.contains("no course description available")
        || lowered.contains("no description available")
        || lowered.contains("no information available")
    {
        String::new()
    } else {
        text
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CourseFee {
    pub description: String,
    pub amount: Option<String>,
}

pub fn course_fees(html: &str) -> Vec<CourseFee> {
    let text = plain_text(html);
    let lowered = text.to_ascii_lowercase();
    if lowered.contains("no fee information")
        || lowered.contains("no fees")
        || lowered.contains("no information available")
    {
        return Vec::new();
    }
    let mut fees = Vec::new();
    let row_re = Regex::new(r"(?is)<tr[^>]*>([\s\S]*?)</tr>").unwrap();
    let cell_re = Regex::new(r"(?is)<t[dh][^>]*>([\s\S]*?)</t[dh]>").unwrap();
    for row in row_re.captures_iter(html) {
        let cells: Vec<String> = cell_re
            .captures_iter(&row[1])
            .map(|c| plain_text(&c[1]).trim().to_string())
            .filter(|c| !c.is_empty())
            .collect();
        if cells.is_empty() {
            continue;
        }
        let first = &cells[0];
        if first.eq_ignore_ascii_case("fee")
            || first.eq_ignore_ascii_case("fee type")
            || first.eq_ignore_ascii_case("description")
        {
            continue;
        }
        let description = first.clone();
        let amount = cells.get(1).cloned();
        fees.push(CourseFee {
            description,
            amount,
        });
    }
    if fees.is_empty() && !is_full_document(html) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.to_ascii_lowercase().starts_with("fee")
                || trimmed.to_ascii_lowercase().contains("no fee")
            {
                continue;
            }
            if trimmed.contains('$') && trimmed.chars().count() <= 120 {
                fees.push(CourseFee {
                    description: trimmed.to_string(),
                    amount: None,
                });
            }
        }
    }
    fees
}

fn is_attribute_code(s: &str) -> bool {
    (1..=6).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn course_attributes(html: &str) -> Vec<String> {
    let text = plain_text(html);
    let lowered = text.to_ascii_lowercase();
    if lowered.contains("no attribute information")
        || lowered.contains("no attributes")
        || lowered.contains("no information available")
    {
        return Vec::new();
    }
    let mut attrs = Vec::new();
    let row_re = Regex::new(r"(?is)<tr[^>]*>([\s\S]*?)</tr>").unwrap();
    let cell_re = Regex::new(r"(?is)<t[dh][^>]*>([\s\S]*?)</t[dh]>").unwrap();
    for row in row_re.captures_iter(html) {
        let cells: Vec<String> = cell_re
            .captures_iter(&row[1])
            .map(|c| plain_text(&c[1]).trim().to_string())
            .filter(|c| !c.is_empty())
            .collect();
        if cells.is_empty() {
            continue;
        }
        if cells[0].eq_ignore_ascii_case("attribute")
            || cells[0].eq_ignore_ascii_case("code")
            || cells[0].eq_ignore_ascii_case("description")
        {
            continue;
        }
        let item = if cells.len() >= 2 && is_attribute_code(&cells[0]) {
            cells[1].clone()
        } else {
            cells[0].clone()
        };
        if !attrs.contains(&item) {
            attrs.push(item);
        }
    }
    if attrs.is_empty() && !is_full_document(html) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.to_ascii_lowercase().starts_with("attribute")
                || trimmed.to_ascii_lowercase().contains("no attribute")
            {
                continue;
            }
            if trimmed.chars().count() <= 80 && !attrs.contains(&trimmed.to_string()) {
                attrs.push(trimmed.to_string());
            }
        }
    }
    attrs
}

#[derive(Clone, Debug, Default)]
pub struct CatalogDetails {
    pub title: Option<String>,
    pub college: Option<String>,
    pub department: Option<String>,
    pub min_credits: Option<f64>,
    pub max_credits: Option<f64>,
}

pub fn catalog_details(html: &str) -> CatalogDetails {
    let lines: Vec<String> = plain_text(html)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    fn value(lines: &[String], label: &str) -> Option<String> {
        let i = lines.iter().position(|l| l.starts_with(label))?;
        let inline = lines[i][label.len()..].trim().to_string();
        if !inline.is_empty() {
            return Some(inline);
        }
        let next = lines.get(i + 1)?;
        if next.ends_with(':') {
            None
        } else {
            Some(next.clone())
        }
    }
    fn strip_code(s: Option<String>) -> Option<String> {
        let s = s?;
        let mut parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() > 1 {
            if let Some(last) = parts.last() {
                if last.len() <= 4
                    && last
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                {
                    parts.pop();
                }
            }
        }
        Some(parts.join(" "))
    }
    let credits = value(&lines, "Credit Hours:").and_then(|t| credit_range(&t));
    CatalogDetails {
        title: value(&lines, "Title:"),
        college: strip_code(value(&lines, "College:")).map(|s| expand_college_name(&s)),
        department: strip_code(value(&lines, "Department:")).map(|s| expand_college_name(&s)),
        min_credits: credits.map(|c| c.0),
        max_credits: credits.map(|c| c.1),
    }
}

pub fn credit_range(text: &str) -> Option<(f64, f64)> {
    let nums: Vec<f64> = Regex::new(r"\d+(?:\.\d+)?")
        .unwrap()
        .find_iter(text)
        .filter_map(|m| m.as_str().parse().ok())
        .collect();
    let first = *nums.first()?;
    let second = nums.get(1).copied().unwrap_or(first);
    Some((first.min(second), first.max(second)))
}

pub fn expand_college_name(s: &str) -> String {
    let mut out = format!(" {s} ");
    for (from, to) in [
        (" Coll of ", " College of "),
        (" Col of ", " College of "),
        (" Coll ", " College "),
        (" Comp Sciences ", " Computer Sciences "),
        (" Hlth ", " Health "),
        (" Sci ", " Science "),
        (" Engr ", " Engineering "),
        (" Prof ", " Professional "),
        (" School Business ", " School of Business "),
        (" Soc Sci ", " Social Sciences "),
    ] {
        out = out.replace(from, to);
    }
    out.trim().to_string()
}

pub fn mutual_exclusions(html: &str, subjects: &SubjectLookup) -> Vec<CourseKey> {
    let text = plain_text(html);
    if text.to_ascii_lowercase().contains("no mutual exclusion") {
        return vec![];
    }
    let mut keys = Vec::new();
    if let Some(rows) = table_rows(html) {
        for cells in rows {
            let cells: Vec<String> = cells.iter().map(|c| c.trim().to_string()).collect();
            for i in 0..cells.len().saturating_sub(1) {
                if is_subject_text(&cells[i]) && is_course_number(&cells[i + 1]) {
                    push_unique(
                        &mut keys,
                        CourseKey {
                            subject: subjects.code(&cells[i]),
                            number: cells[i + 1].clone(),
                        },
                    );
                    break;
                }
            }
        }
    }
    if keys.is_empty() {
        for cap in Regex::new(r"\b([A-Z]{2,6})\s?(\d{3,4}[A-Z]?)\b")
            .unwrap()
            .captures_iter(&text)
        {
            push_unique(
                &mut keys,
                CourseKey {
                    subject: cap[1].to_string(),
                    number: cap[2].to_string(),
                },
            );
        }
    }
    keys
}

fn push_unique(keys: &mut Vec<CourseKey>, key: CourseKey) {
    if !keys.contains(&key) {
        keys.push(key);
    }
}

fn is_subject_text(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic()) && !is_course_number(text)
}

fn is_course_number(text: &str) -> bool {
    (3..=5).contains(&text.len())
        && text.chars().next().is_some_and(|c| c.is_ascii_digit())
        && text.chars().all(|c| c.is_ascii_alphanumeric())
}

pub fn catalog_lists(items: &[(String, String)], course: &CourseKey) -> bool {
    let wanted = format!("{}{}", course.subject, course.number)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    items.iter().any(|(code, _)| {
        code.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase()
            == wanted
    })
}

/// Attempts in `BannerClient.perform` before a retryable failure is given up.
pub const MAX_ATTEMPTS: u32 = 4;
/// Independent search sessions used by `fetch_all_sections` (one request in flight per cookie).
pub const SECTION_PARALLELISM: usize = 4;

/// 429 and 5xx are retried. Other HTTP statuses are not.
pub fn should_retry_status(code: u16) -> bool {
    code == 429 || code >= 500
}

/// Sleep length and the next base delay. `attempt` is 1-based. `None` on the last try,
/// so four attempts sleep after the first three only. Jitter is clamped to `0..=0.5`.
pub fn backoff(attempt: u32, delay: f64, jitter: f64) -> Option<(f64, f64)> {
    if attempt == 0 || attempt >= MAX_ATTEMPTS {
        return None;
    }
    let jitter = jitter.clamp(0.0, 0.5);
    Some((delay + jitter, (delay * 2.0).min(20.0)))
}

/// Pages for each search session. Page `n` is session `n % sessions`, so one cookie
/// never has two requests in flight. Extra parallelism beyond the page count is unused.
pub fn session_pages(page_count: usize, parallelism: usize) -> Vec<Vec<usize>> {
    page_streams(page_count, parallelism)
        .map(Iterator::collect)
        .collect()
}

fn page_streams(
    page_count: usize,
    parallelism: usize,
) -> impl ExactSizeIterator<Item = impl Iterator<Item = usize>> {
    let sessions = parallelism.max(1).min(page_count);
    (0..sessions).map(move |worker| (worker..page_count).step_by(sessions))
}

/// Query URL for one section's faculty meeting times. Values are percent-encoded.
fn faculty_url(ssb: &str, term: &str, crn: &str) -> String {
    format!(
        "{ssb}searchResults/getFacultyMeetingTimes?{}",
        section_form_body(term, crn)
    )
}

/// Query URL for one page of section search results. Values are percent-encoded.
fn search_url(
    ssb: &str,
    term: &str,
    subject: Option<&str>,
    number: Option<&str>,
    offset: i32,
    page_size: i32,
) -> String {
    let mut url = format!(
        "{ssb}searchResults/searchResults?txt_term={}&pageOffset={offset}&pageMaxSize={page_size}&sortColumn=subjectDescription&sortDirection=asc",
        percent_encode(term)
    );
    if let Some(subject) = subject {
        url.push_str(&format!("&txt_subject={}", percent_encode(subject)));
    }
    if let Some(number) = number {
        url.push_str(&format!("&txt_courseNumber={}", percent_encode(number)));
    }
    url
}

/// Shared query string and POST body for per-section requests.
fn section_form_body(term: &str, crn: &str) -> String {
    format!(
        "term={}&courseReferenceNumber={}",
        percent_encode(term),
        percent_encode(crn)
    )
}

/// Form body for the session search start endpoint. Values are percent-encoded.
fn session_form_body(term: &str) -> String {
    format!(
        "term={}&studyPath=&studyPathText=&startDatepicker=&endDatepicker=",
        percent_encode(term)
    )
}

/// Query URL for term-scoped lookup lists (subjects, campuses, attributes). Values are percent-encoded.
fn term_list_url(ssb: &str, endpoint: &str, term: &str, max: usize) -> String {
    format!(
        "{ssb}classSearch/{endpoint}?searchTerm=&term={}&offset=1&max={max}",
        percent_encode(term)
    )
}

/// Percent-encodes everything except RFC 3986 unreserved characters.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn jitter_seconds() -> f64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    f64::from(nanos % 501) / 1000.0
}

struct BannerResponse {
    body: String,
    cookie: String,
}

enum Attempt {
    Ready(BannerResponse),
    Retry(String),
    Stop(String),
}

/// Read the body inside the retry loop. A dropped connection can fail after the
/// headers arrive. JSON and HTML parsing stay outside so bad payloads are not retried.
fn classify(result: Result<ureq::Response, ureq::Error>) -> Attempt {
    let response = match result {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(error)) => return Attempt::Retry(error.to_string()),
    };
    // ureq can return a final redirect or a 304 as Ok.
    let status = response.status();
    if should_retry_status(status) {
        return Attempt::Retry(format!("HTTP {status}"));
    }
    if !(200..300).contains(&status) {
        return Attempt::Stop(format!("HTTP {status}"));
    }
    let cookie = response
        .all("set-cookie")
        .into_iter()
        .filter_map(|header| header.split(';').next().map(str::trim))
        .filter(|part| {
            part.split_once('=')
                .is_some_and(|(name, value)| !name.trim().is_empty() && !value.trim().is_empty())
        })
        .collect::<Vec<_>>()
        .join("; ");
    match response.into_string() {
        Ok(body) => Attempt::Ready(BannerResponse { body, cookie }),
        Err(error) => Attempt::Retry(error.to_string()),
    }
}

fn perform(request: impl Fn() -> Attempt) -> Result<BannerResponse, String> {
    perform_with_backoff(request, jitter_seconds, std::thread::sleep)
}

fn perform_with_backoff(
    mut request: impl FnMut() -> Attempt,
    jitter: impl Fn() -> f64,
    mut sleep: impl FnMut(std::time::Duration),
) -> Result<BannerResponse, String> {
    let mut delay = 1.0;
    let mut last = String::from("Banner request failed");
    for attempt in 1..=MAX_ATTEMPTS {
        match request() {
            Attempt::Ready(response) => return Ok(response),
            Attempt::Stop(message) => return Err(message),
            Attempt::Retry(message) => last = message,
        }
        if let Some((sleep_for, next)) = backoff(attempt, delay, jitter()) {
            sleep(std::time::Duration::from_secs_f64(sleep_for));
            delay = next;
        }
    }
    Err(last)
}

struct SectionPage {
    total: Option<usize>,
    rows: Vec<BannerSection>,
}

impl SectionPage {
    fn decode(
        mut value: serde_json::Value,
        term: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Self, String> {
        let page = value
            .as_object_mut()
            .ok_or("Expected a Banner section page")?;
        let success = match page.get("success") {
            None | Some(serde_json::Value::Null) => false,
            Some(serde_json::Value::Bool(true)) => true,
            _ => return Err("Banner did not return a successful section search".into()),
        };
        // Some single-course responses omit the count. A term probe always needs it.
        let total = page
            .get("totalCount")
            .map(|value| {
                value
                    .as_f64()
                    .filter(|n| n.fract() == 0.0 && (0.0..=i32::MAX as f64).contains(n))
                    .map(|n| n as usize)
                    .ok_or("Invalid Banner section count")
            })
            .transpose()?;
        let rows: Vec<BannerSection> = match page.remove("data") {
            Some(serde_json::Value::Array(items)) => items
                .into_iter()
                .map(|item| {
                    if !item.is_object() {
                        return Err("Expected a Banner section".to_string());
                    }
                    serde_json::from_value(item).map_err(|error| error.to_string())
                })
                .collect::<Result<_, _>>()?,
            Some(serde_json::Value::Null) if success || total == Some(0) => vec![],
            _ => return Err("Banner did not return a section list".into()),
        };
        if rows.len() > limit
            || total.is_some_and(|n| n.saturating_sub(offset).min(limit) != rows.len())
        {
            return Err("Banner returned an incomplete section list".into());
        }
        if let Some(term) = term {
            if rows
                .iter()
                .any(|row| row.term.as_deref().is_some_and(|code| code != term))
            {
                return Err("Banner returned sections for a different term".into());
            }
        }
        Ok(Self { total, rows })
    }

    // Banner treats course numbers as prefixes. Validate the whole page before filtering.
    fn for_course(self, key: &CourseKey) -> impl Iterator<Item = BannerSection> + '_ {
        self.rows
            .into_iter()
            .filter(move |row| row.subject == key.subject && row.course_number == key.number)
    }
}

#[derive(serde::Deserialize)]
struct CodeDescription {
    #[serde(deserialize_with = "catalog::nonblank")]
    code: String,
    description: String,
}

fn faculty_instructors(body: &str) -> Result<Vec<Instructor>, String> {
    #[derive(serde::Deserialize)]
    struct FacultyMeetingTimes {
        fmt: Option<Vec<BannerMeetingFaculty>>,
    }
    let response: FacultyMeetingTimes =
        serde_json::from_str(body).map_err(|error| error.to_string())?;
    let mut seen = HashSet::new();
    let mut instructors: Vec<_> = response
        .fmt
        .unwrap_or_default()
        .into_iter()
        .flat_map(|meeting| meeting.faculty.unwrap_or_default())
        .filter_map(|faculty| faculty.to_instructor())
        .filter(|instructor| seen.insert(instructor.name.clone()))
        .collect();
    instructors.sort_by_key(|instructor| !instructor.primary);
    Ok(instructors)
}

#[derive(Clone, Debug)]
pub struct BannerClient {
    pub base: String,
}

impl Default for BannerClient {
    fn default() -> Self {
        Self {
            base: "https://nubanner.neu.edu".into(),
        }
    }
}

/// Fall 2026 Computer Science, BSCS (Boston) page on catalog.northeastern.edu.
pub const DEFAULT_CATALOG_PATH: &str =
    "undergraduate/computer-information-science/computer-science/bscs/";

/// Join a site origin and a catalog path. A missing slash used to produce
/// `catalog.northeastern.eduundergraduate/...`, which does not resolve.
pub fn join_url(base: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

impl BannerClient {
    pub fn get(&self, path: &str) -> Result<String, String> {
        let url = join_url(&self.base, path);
        perform(|| {
            classify(
                ureq::get(&url)
                    .timeout(std::time::Duration::from_secs(20))
                    .call(),
            )
        })
        .map(|response| response.body)
    }

    pub fn refresh_course(
        &self,
        catalog: &mut TermCatalog,
        key: &CourseKey,
        now: f64,
    ) -> Result<bool, String> {
        let term = catalog.term.code.clone();
        let fresh = self.fetch_course_sections(&term, key)?;
        let cross_listed: HashSet<_> = fresh
            .iter()
            .filter(|section| {
                section
                    .cross_list
                    .as_deref()
                    .is_some_and(|group| !group.trim().is_empty())
            })
            .map(|section| section.course_reference_number.clone())
            .collect();
        let cached_cross_lists: HashMap<_, _> = catalog
            .sections
            .iter()
            .filter(|section| cross_listed.contains(&section.crn))
            .map(|section| (section.crn.clone(), section.cross_list_crns.clone()))
            .collect();
        if !catalog::apply_course_refresh(catalog, key, &fresh, now) {
            return Ok(false);
        }
        if !cross_listed.is_empty() {
            let subjects = SubjectLookup::new(&catalog.subjects);
            for section in catalog
                .sections
                .iter_mut()
                .filter(|section| cross_listed.contains(&section.crn))
            {
                if let Some(cached) = cached_cross_lists.get(&section.crn) {
                    for crn in cached {
                        if !section.cross_list_crns.contains(crn) {
                            section.cross_list_crns.push(crn.clone());
                        }
                    }
                }
                if let Ok(html) = self.post_section_form("getXlstSections", &term, &section.crn) {
                    let links: Vec<_> = catalog::cross_listed_sections(&html, &subjects)
                        .into_iter()
                        .map(|link| link.crn)
                        .filter(|crn| crn != &section.crn)
                        .collect();
                    if !links.is_empty() {
                        section.cross_list_crns = links;
                    }
                }
            }
        }
        let refresh_restrictions = catalog
            .courses
            .iter()
            .any(|course| &course.key() == key && course.details_loaded);
        // Section availability remains useful if optional metadata is unavailable.
        let _ = self.load_course_metadata(catalog, key);
        self.fill_section_details(catalog, key, refresh_restrictions);
        Ok(true)
    }

    /// Load missing course and section details on demand.
    pub fn load_course_details(
        &self,
        catalog: &mut TermCatalog,
        key: &CourseKey,
    ) -> Result<(), String> {
        self.load_course_metadata(catalog, key)?;
        self.fill_section_details(catalog, key, false);
        Ok(())
    }

    fn load_course_metadata(
        &self,
        catalog: &mut TermCatalog,
        key: &CourseKey,
    ) -> Result<(), String> {
        let Some(course) = catalog
            .courses
            .iter_mut()
            .find(|course| &course.key() == key)
        else {
            return Ok(());
        };
        let Some(first) = catalog
            .sections
            .iter()
            .find(|section| &section.course_key() == key)
        else {
            return Ok(());
        };
        let term = &catalog.term.code;
        if !course.details_loaded {
            let crn = &first.crn;
            let subjects = SubjectLookup::new(&catalog.subjects);
            let description_html = self.post_section_form("getCourseDescription", term, crn)?;
            let prereq_html = self.post_section_form("getSectionPrerequisites", term, crn)?;
            let coreq_html = self.post_section_form("getCorequisites", term, crn)?;
            let details_html = self.post_section_form("getSectionCatalogDetails", term, crn)?;
            let details = catalog_details(&details_html);
            course.description = description(&description_html);
            course.prereqs = prerequisites(&prereq_html, &subjects);
            course.coreqs = corequisites(&coreq_html, &subjects);
            if let Some(title) = details.title.filter(|_| !course.special_topics) {
                course.title = title;
            }
            course.college = details.college.or(course.college.take());
            course.department = details.department.or(course.department.take());
            course.details_loaded = true;
        }
        if course.special_topics {
            for section in catalog
                .sections
                .iter_mut()
                .filter(|section| &section.course_key() == key && section.description.is_none())
            {
                let html = self.post_section_form("getCourseDescription", term, &section.crn)?;
                section.description = Some(description(&html));
            }
        }
        Ok(())
    }

    fn fill_section_details(
        &self,
        catalog: &mut TermCatalog,
        key: &CourseKey,
        refresh_restrictions: bool,
    ) {
        let term = &catalog.term.code;
        let mut restriction_requested = false;
        for section in catalog
            .sections
            .iter_mut()
            .filter(|section| &section.course_key() == key)
        {
            if section.instructors.is_none() {
                let url = faculty_url(&self.ssb(), term, &section.crn);
                if let Ok(instructors) = self.get(&url).and_then(|body| faculty_instructors(&body))
                {
                    section.instructors = Some(instructors);
                }
            }
            if refresh_restrictions || section.restrictions.is_none() {
                if restriction_requested {
                    std::thread::sleep(Self::RESTRICTION_GAP);
                }
                restriction_requested = true;
                if let Some(restrictions) = self
                    .post_section_form("getRestrictions", term, &section.crn)
                    .ok()
                    .and_then(|html| enrollment_restrictions(&html))
                {
                    section.restrictions = Some(restrictions);
                }
            }
        }
    }

    /// Open a Banner search session and read current seats for one course.
    /// Propagate errors so a caller can keep the previous counts.
    pub fn live_seats(
        &self,
        term: &str,
        subject: &str,
        number: &str,
    ) -> Result<Vec<LiveSeat>, String> {
        let key = CourseKey {
            subject: subject.into(),
            number: number.into(),
        };
        Ok(self
            .fetch_course_sections(term, &key)?
            .into_iter()
            .map(LiveSeat::from)
            .collect())
    }

    /// Current seats for each distinct subject and number. One failure fails the batch
    /// so a watchlist check is not mixed with stale snapshot counts.
    pub fn live_seats_for_keys(
        &self,
        term: &str,
        keys: &[(String, String)],
    ) -> Result<Vec<LiveSeat>, String> {
        let mut all = Vec::new();
        let mut seen = HashSet::new();
        for (subject, number) in keys {
            for seat in self.live_seats(term, subject, number)? {
                if seen.insert(seat.crn.clone()) {
                    all.push(seat);
                }
            }
        }
        Ok(all)
    }

    fn ssb(&self) -> String {
        if self.base.contains("StudentRegistrationSsb") {
            let base = self.base.trim_end_matches('/');
            format!("{base}/")
        } else {
            format!(
                "{}/StudentRegistrationSsb/ssb/",
                self.base.trim_end_matches('/')
            )
        }
    }

    pub fn fetch_terms(&self, max: i32) -> Result<Vec<Term>, String> {
        let url = format!(
            "{}classSearch/getTerms?offset=1&max={max}&searchTerm=",
            self.ssb()
        );
        let terms = self.reference_data(&url)?;
        if terms
            .iter()
            .any(|row| !crate::archive::valid_term_code(&row.code))
        {
            return Err("Invalid Banner term code".into());
        }
        Ok(terms
            .into_iter()
            .map(|row| Term {
                code: row.code,
                banner_description: crate::html::decode_entities(&row.description),
            })
            .collect())
    }

    pub fn open_session(&self, term: &str) -> Result<String, String> {
        let url = format!("{}term/search?mode=search", self.ssb());
        let body = session_form_body(term);
        let opened = perform(|| {
            classify(
                ureq::post(&url)
                    .set(
                        "Content-Type",
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .timeout(std::time::Duration::from_secs(30))
                    .send_string(&body),
            )
        })?;
        if opened.cookie.is_empty() {
            Err("Banner did not start a search session".into())
        } else {
            Ok(opened.cookie)
        }
    }

    pub fn search_page(
        &self,
        cookie: &str,
        term: &str,
        subject: Option<&str>,
        number: Option<&str>,
        offset: i32,
        page_size: i32,
    ) -> Result<serde_json::Value, String> {
        let url = search_url(&self.ssb(), term, subject, number, offset, page_size);
        let body = perform(|| {
            classify(
                ureq::get(&url)
                    .set("Cookie", cookie)
                    .timeout(std::time::Duration::from_secs(40))
                    .call(),
            )
        })?
        .body;
        serde_json::from_str(&body).map_err(|e| e.to_string())
    }

    fn sections(
        &self,
        cookie: &str,
        term: &str,
        course: Option<&CourseKey>,
        offset: usize,
        limit: usize,
    ) -> Result<SectionPage, String> {
        let value = self.search_page(
            cookie,
            term,
            course.map(|key| key.subject.as_str()),
            course.map(|key| key.number.as_str()),
            offset as i32,
            limit as i32,
        )?;
        SectionPage::decode(value, Some(term), offset, limit)
    }

    /// Every section in a term. One session per worker, with results restored to page order.
    pub fn fetch_all_sections(&self, term: &str) -> Result<Vec<BannerSection>, String> {
        const PAGE_SIZE: usize = 500;
        let first = self.open_session(term)?;
        let probe = self.sections(&first, term, None, 0, 1)?;
        let total = probe.total.ok_or("Missing Banner section count")?;
        if total == 0 {
            return Ok(vec![]);
        }
        let page_count = total.div_ceil(PAGE_SIZE);
        let streams = page_streams(page_count, SECTION_PARALLELISM);
        let mut cookies = vec![first];
        for _ in 1..streams.len() {
            cookies.push(self.open_session(term)?);
        }
        // Do not allocate pages based on the remote count before receiving them.
        let mut by_page = std::collections::BTreeMap::new();
        std::thread::scope(|scope| -> Result<(), String> {
            let mut joins = Vec::new();
            for (cookie, pages) in cookies.into_iter().zip(streams) {
                joins.push(scope.spawn(move || -> Result<_, String> {
                    let mut found = Vec::new();
                    for page in pages {
                        let offset = page * PAGE_SIZE;
                        let data = self.sections(&cookie, term, None, offset, PAGE_SIZE)?;
                        if data.total.is_some_and(|n| n != total)
                            || data.rows.len() != (total - offset).min(PAGE_SIZE)
                        {
                            return Err("Banner returned an incomplete term".into());
                        }
                        found.push((page, data.rows));
                    }
                    Ok(found)
                }));
            }
            for join in joins {
                by_page.extend(join.join().map_err(|_| "A section fetch stopped.")??);
            }
            Ok(())
        })?;
        let mut seen = HashSet::new();
        Ok(by_page
            .into_values()
            .flatten()
            .filter(|row| seen.insert(row.course_reference_number.clone()))
            .collect())
    }

    /// Fetch every section returned for one exact course number.
    pub fn fetch_course_sections(
        &self,
        term: &str,
        key: &CourseKey,
    ) -> Result<Vec<BannerSection>, String> {
        const PAGE_SIZE: usize = 500;
        let cookie = self.open_session(term)?;
        let mut sections = Vec::new();
        let mut seen = HashSet::new();
        let mut offset = 0;
        let mut total = None;
        loop {
            let page = self.sections(&cookie, term, Some(key), offset, PAGE_SIZE)?;
            if offset != 0 && page.total != total {
                return Err("Banner section count changed during the search".into());
            }
            total = page.total;
            sections.extend(
                page.for_course(key)
                    .filter(|row| seen.insert(row.course_reference_number.clone())),
            );
            offset += PAGE_SIZE;
            if total.is_none_or(|n| n <= offset) {
                return Ok(sections);
            }
        }
    }

    pub fn fetch_offered(
        &self,
        term: &str,
        courses: &[CourseKey],
    ) -> Result<HashSet<CourseKey>, String> {
        if courses.is_empty() {
            return Ok(HashSet::new());
        }
        let cookie = self.open_session(term)?;
        let mut offered = HashSet::new();
        for (index, key) in courses.iter().enumerate() {
            if index > 0 {
                let url = format!("{}classSearch/resetDataForm", self.ssb());
                perform(|| {
                    classify(
                        ureq::post(&url)
                            .set("Cookie", &cookie)
                            .timeout(std::time::Duration::from_secs(20))
                            .call(),
                    )
                })?;
            }
            let page = self.sections(&cookie, term, Some(key), 0, 20)?;
            if page.for_course(key).next().is_some() {
                offered.insert(key.clone());
            }
        }
        Ok(offered)
    }

    pub fn catalog_lists_course(&self, course: &CourseKey, term: &str) -> Result<bool, String> {
        let url = format!(
            "{}courseSearch/get_subjectcoursecombo?searchTerm={}%20{}&term={}&offset=1&max=10",
            self.ssb(),
            percent_encode(&course.subject),
            percent_encode(&course.number),
            percent_encode(term)
        );
        Ok(catalog_lists(&self.code_list(&url)?, course))
    }

    pub fn fetch_subjects(&self, term: &str) -> Result<Vec<Subject>, String> {
        self.code_list(&term_list_url(&self.ssb(), "get_subject", term, 900))
            .map(|rows| {
                rows.into_iter()
                    .map(|(code, name)| Subject { code, name })
                    .collect()
            })
    }

    pub fn fetch_campuses(&self, term: &str) -> Result<Vec<Campus>, String> {
        self.code_list(&term_list_url(&self.ssb(), "get_campus", term, 200))
            .map(|rows| {
                rows.into_iter()
                    .map(|(code, name)| Campus { code, name })
                    .collect()
            })
    }

    pub fn fetch_attributes(&self, term: &str) -> Result<Vec<AttributeInfo>, String> {
        self.code_list(&term_list_url(&self.ssb(), "get_attribute", term, 500))
            .map(|rows| {
                rows.into_iter()
                    .map(|(code, name)| AttributeInfo { code, name })
                    .collect()
            })
    }

    fn reference_data(&self, url: &str) -> Result<Vec<CodeDescription>, String> {
        serde_json::from_str(&self.get(url)?).map_err(|error| error.to_string())
    }

    fn code_list(&self, url: &str) -> Result<Vec<(String, String)>, String> {
        Ok(self
            .reference_data(url)?
            .into_iter()
            .map(|row| {
                (
                    row.code,
                    crate::html::decode_entities(&row.description)
                        .trim()
                        .to_string(),
                )
            })
            .collect())
    }

    pub fn catalog_page_url(term: &str, course: &CourseKey) -> String {
        format!(
            "https://bnrordsp.neu.edu/ssb-prod/bwckctlg.p_disp_course_detail?cat_term_in={}&subj_code_in={}&crse_numb_in={}",
            percent_encode(term.trim()),
            percent_encode(course.subject.trim()),
            percent_encode(course.number.trim())
        )
    }

    fn post_course_form(
        &self,
        path: &str,
        term: &str,
        course: &CourseKey,
    ) -> Result<String, String> {
        let url = format!("{}{path}", self.ssb());
        let body = format!(
            "term={}&subjectCode={}&courseNumber={}",
            percent_encode(term),
            percent_encode(&course.subject),
            percent_encode(&course.number)
        );
        perform(|| {
            classify(
                ureq::post(&url)
                    .set(
                        "Content-Type",
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .timeout(std::time::Duration::from_secs(25))
                    .send_string(&body),
            )
        })
        .map(|response| response.body)
    }

    /// Pause between section restriction requests so a course open does not hammer Banner.
    pub const RESTRICTION_GAP: std::time::Duration = std::time::Duration::from_millis(300);

    fn post_section_form(&self, endpoint: &str, term: &str, crn: &str) -> Result<String, String> {
        let url = format!("{}searchResults/{endpoint}", self.ssb());
        let body = section_form_body(term, crn);
        perform(|| {
            classify(
                ureq::post(&url)
                    .set(
                        "Content-Type",
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .timeout(std::time::Duration::from_secs(25))
                    .send_string(&body),
            )
        })
        .map(|response| response.body)
    }

    /// Catalog entry for one course in one term. `None` when that catalog does not list it.
    /// Requisites and credits are required. The description may fail on its own. Mutual
    /// exclusions are required here because the entry is cached.
    pub fn fetch_course_info(
        &self,
        course: &CourseKey,
        term: &str,
        subjects: &SubjectLookup,
        now: f64,
    ) -> Result<Option<crate::course_info::CourseInfo>, String> {
        let control = LookupControl::paced(false, &|| true);
        let Some(page) = self.fetch_course_page(course, term, subjects, now, &control)? else {
            return Ok(None);
        };
        if let Some(error) = page.exclusions.error() {
            return Err(error.to_string());
        }
        Ok(Some(page.info))
    }

    /// The catalog page for one course in one term, fetched one request at a time with
    /// `control.pause` between requests. `None` when the term's catalog does not list it.
    ///
    /// Required: the listing check, catalog details, prerequisites, corequisites (an error
    /// returns at once). Independent sections: description, mutual exclusions and, with
    /// `control.extras`, attributes, restrictions and fees. Each can fail alone. After the
    /// first failed request no further request is made and the sections not yet asked are
    /// marked failed, so a struggling Banner is not asked again and again.
    pub fn fetch_course_page(
        &self,
        course: &CourseKey,
        term: &str,
        subjects: &SubjectLookup,
        now: f64,
        control: &LookupControl,
    ) -> Result<Option<MissingCoursePage>, String> {
        let mut issued = 0usize;
        let mut gate = || -> Result<(), String> {
            if !(control.wanted)() {
                return Err(LOOKUP_CANCELLED.to_string());
            }
            if issued > 0 {
                (control.pause)();
            }
            issued += 1;
            Ok(())
        };
        gate()?;
        if !self.catalog_lists_course(course, term)? {
            return Ok(None);
        }
        gate()?;
        let details_html =
            self.post_course_form("courseSearchResults/getCourseCatalogDetails", term, course)?;
        gate()?;
        let prereq_html =
            self.post_course_form("courseSearchResults/getPrerequisites", term, course)?;
        gate()?;
        let coreq_html =
            self.post_course_form("courseSearchResults/getCorequisites", term, course)?;

        let mut stopped: Option<String> = None;
        let mut section = |endpoint: &str| -> Result<Result<String, String>, String> {
            if let Some(reason) = &stopped {
                return Ok(Err(format!("Not checked: {reason}")));
            }
            gate()?;
            let result = self.post_course_form(endpoint, term, course);
            if let Err(error) = &result {
                stopped = Some(error.clone());
            }
            Ok(result)
        };
        let description_html = section("courseSearchResults/getCourseDescription")?;
        let exclusion_html = section("courseSearchResults/getCourseMutuallyExclusions")?;
        let extras = if control.extras {
            Some((
                section("courseSearchResults/getCourseAttributes")?,
                section("courseSearchResults/getRestrictions")?,
                section("courseSearchResults/getFees")?,
            ))
        } else {
            None
        };

        let details = catalog_details(&details_html);
        let description_text = description_html
            .as_ref()
            .ok()
            .map(|html| description(html))
            .filter(|text| !text.is_empty());
        let exclusions = match exclusion_html {
            Ok(html) => Section::Loaded(mutual_exclusions(&html, subjects)),
            Err(error) => Section::Failed(error),
        };
        let mut info = crate::course_info::CourseInfo {
            key: course.clone(),
            title: details.title.unwrap_or_default(),
            description: description_text,
            min_credits: details.min_credits,
            max_credits: details.max_credits,
            prerequisites: prerequisites(&prereq_html, subjects),
            corequisites: corequisites(&coreq_html, subjects),
            equivalents: Vec::new(),
            source_term: term.to_string(),
            is_retired: None,
            fetched_at: now,
        };
        if let Section::Loaded(keys) = &exclusions {
            info = info.with_equivalents(keys.clone());
        }
        let (attributes, restrictions, fees) = match extras {
            Some((attributes, restrictions, fees)) => (
                Some(into_section(attributes, |html| {
                    if is_full_document(html) {
                        return Err(UNEXPECTED_PAGE.to_string());
                    }
                    Ok(course_attributes(html))
                })),
                Some(into_section(restrictions, |html| {
                    enrollment_restrictions(html).ok_or_else(|| UNEXPECTED_PAGE.to_string())
                })),
                Some(into_section(fees, |html| {
                    if is_full_document(html) {
                        return Err(UNEXPECTED_PAGE.to_string());
                    }
                    Ok(course_fees(html))
                })),
            ),
            None => (None, None, None),
        };
        Ok(Some(MissingCoursePage {
            info,
            description: match description_html {
                Ok(_) => Section::Loaded(()),
                Err(error) => Section::Failed(error),
            },
            exclusions,
            attributes,
            restrictions,
            fees,
        }))
    }
}

/// Error text of a lookup stopped because nobody wants the answer any more.
pub const LOOKUP_CANCELLED: &str = "Lookup cancelled";
const UNEXPECTED_PAGE: &str = "Banner returned an unexpected page";

/// Knobs for `BannerClient::fetch_course_page`.
pub struct LookupControl<'a> {
    /// Also ask for attributes, restrictions and fees.
    pub extras: bool,
    /// Checked before every request. False stops the lookup with `LOOKUP_CANCELLED`.
    pub wanted: &'a dyn Fn() -> bool,
    /// Called between two requests.
    pub pause: &'a dyn Fn(),
}

impl<'a> LookupControl<'a> {
    /// Sleeps `BannerClient::RESTRICTION_GAP` between requests.
    pub fn paced(extras: bool, wanted: &'a dyn Fn() -> bool) -> Self {
        Self {
            extras,
            wanted,
            pause: &|| std::thread::sleep(BannerClient::RESTRICTION_GAP),
        }
    }
}

fn into_section<T>(
    fetched: Result<String, String>,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Section<T> {
    match fetched.and_then(|html| parse(&html)) {
        Ok(value) => Section::Loaded(value),
        Err(error) => Section::Failed(error),
    }
}

/// A whole HTML document (page chrome) rather than the fragment an endpoint returns.
fn is_full_document(html: &str) -> bool {
    let lowered = html.to_ascii_lowercase();
    ["<html", "<body", "<head", "<script", "<nav"]
        .iter()
        .any(|tag| lowered.contains(tag))
        && !lowered.contains("<tr")
}

impl crate::offering::OfferingSource for BannerClient {
    fn terms(&self) -> Result<Vec<Term>, String> {
        self.fetch_terms(120)
    }
    fn offered_courses(
        &self,
        term: &str,
        courses: &[CourseKey],
    ) -> Result<HashSet<CourseKey>, String> {
        self.fetch_offered(term, courses)
    }
}

impl crate::course_info::CourseInfoSource for BannerClient {
    fn terms(&self) -> Result<Vec<Term>, String> {
        self.fetch_terms(120)
    }
    fn catalog_entry(
        &self,
        key: &CourseKey,
        term: &str,
    ) -> Result<Option<crate::course_info::CourseInfo>, String> {
        let subjects = self.fetch_subjects(term).unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        self.fetch_course_info(key, term, &SubjectLookup::new(&subjects), now)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveSeat {
    pub crn: String,
    pub seats_remaining: i32,
    pub waitlist_remaining: i32,
    pub waitlist_count: i32,
    pub waitlist_capacity: i32,
    pub seat_capacity: i32,
}

impl From<BannerSection> for LiveSeat {
    fn from(row: BannerSection) -> Self {
        Self {
            seats_remaining: row.seats_remaining(),
            seat_capacity: row.seat_capacity(),
            waitlist_remaining: row.wait_available.unwrap_or(0),
            waitlist_count: row.wait_count.unwrap_or(0),
            waitlist_capacity: row.wait_capacity.unwrap_or(0),
            crn: row.course_reference_number,
        }
    }
}

pub fn parse_live_seats(json: &str, subject: &str, number: &str) -> Result<Vec<LiveSeat>, String> {
    let value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let page = SectionPage::decode(value, None, 0, 500)?;
    let key = CourseKey {
        subject: subject.into(),
        number: number.into(),
    };
    Ok(page.for_course(&key).map(LiveSeat::from).collect())
}

/// Overlay a live seat response onto the snapshot sections a watchlist cares about.
/// A watched CRN that Banner did not return is omitted, so the comparison can mark it missing.
pub fn sections_with_live_seats(
    snapshot: &[CourseSection],
    watched: &[(String, CourseKey)],
    seats: &[LiveSeat],
) -> Vec<CourseSection> {
    let by_crn: HashMap<&str, &LiveSeat> =
        seats.iter().map(|seat| (seat.crn.as_str(), seat)).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (crn, key) in watched {
        let Some(seat) = by_crn.get(crn.as_str()) else {
            continue;
        };
        let mut section = snapshot
            .iter()
            .find(|section| {
                &section.crn == crn
                    && section.subject == key.subject
                    && section.number == key.number
            })
            .cloned()
            .unwrap_or_else(|| section_from_seat(crn, key, seat));
        section.seats_remaining = seat.seats_remaining;
        section.waitlist_remaining = seat.waitlist_remaining;
        section.waitlist_count = seat.waitlist_count;
        section.waitlist_capacity = seat.waitlist_capacity;
        section.seat_capacity = seat.seat_capacity;
        if seen.insert(section.crn.clone()) {
            out.push(section);
        }
    }
    out
}

fn section_from_seat(crn: &str, key: &CourseKey, seat: &LiveSeat) -> CourseSection {
    CourseSection {
        crn: crn.to_string(),
        subject: key.subject.clone(),
        number: key.number.clone(),
        title: String::new(),
        section_number: String::new(),
        part_of_term: String::new(),
        seat_capacity: seat.seat_capacity,
        seats_remaining: seat.seats_remaining,
        enrollment: 0,
        waitlist_capacity: 0,
        waitlist_count: seat.waitlist_count,
        waitlist_remaining: seat.waitlist_remaining,
        class_type: String::new(),
        honors: false,
        campus: String::new(),
        instruction_method: None,
        meetings: Vec::new(),
        instructors: None,
        cross_list_crns: Vec::new(),
        attributes: Vec::new(),
        description: None,
        prereqs: None,
        coreqs: None,
        credit_hours: None,
        credit_hour_low: None,
        credit_hour_high: None,
        credit_hour_indicator: None,
        restrictions: None,
    }
}

/// `09/09/2026` becomes `2026-09-09`. An ISO date is kept. Empty stays absent.
fn banner_slash_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parts: Vec<&str> = raw.split('/').collect();
    if parts.len() == 3 && parts[0].len() <= 2 && parts[1].len() <= 2 && parts[2].len() == 4 {
        return Some(format!(
            "{:0>4}-{:0>2}-{:0>2}",
            parts[2], parts[0], parts[1]
        ));
    }
    Some(raw.to_string())
}

/// Meeting from Banner's compact day string and HHMM times.
pub fn meeting_from_banner(
    days: &str,
    start_hhmm: i32,
    end_hhmm: i32,
    building: &str,
    room: &str,
    start_date: &str,
    end_date: &str,
) -> Meeting {
    let mut set = DaySet(0);
    for ch in days.chars() {
        let bit = match ch {
            'U' => 0,
            'M' => 1,
            'T' => 2,
            'W' => 3,
            'R' => 4,
            'F' => 5,
            'S' => 6,
            _ => continue,
        };
        set.0 |= 1 << bit;
    }
    Meeting {
        days: set,
        start: Some(minutes_from_hhmm(start_hhmm)),
        end: Some(minutes_from_hhmm(end_hhmm)),
        building_code: if building.is_empty() {
            None
        } else {
            Some(building.into())
        },
        building: None,
        room: if room.is_empty() {
            None
        } else {
            Some(room.into())
        },
        campus_code: None,
        kind: "Class".into(),
        start_date: banner_slash_date(start_date),
        end_date: banner_slash_date(end_date),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        faculty_instructors, faculty_url, parse_live_seats, search_url, section_form_body,
        session_form_body, term_list_url, BannerClient, LiveSeat, SectionPage,
    };
    use crate::{catalog, model::*};
    use std::collections::HashMap;

    struct FixtureRequest {
        line: String,
        headers: String,
        body: String,
    }

    fn tcp_fixture<'a>(
        responses: impl IntoIterator<Item = (&'static str, &'static str, &'a str)>,
    ) -> (BannerClient, std::thread::JoinHandle<Vec<FixtureRequest>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = BannerClient {
            base: format!("http://{}", listener.local_addr().unwrap()),
        };
        let responses: Vec<_> = responses
            .into_iter()
            .map(|(status, headers, body)| (status, headers, body.to_owned()))
            .collect();
        let server = std::thread::spawn(move || {
            let mut recorded = Vec::new();
            for (status, headers, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();

                let mut request_headers = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    request_headers.push_str(&line);
                }
                let request_headers = request_headers.to_ascii_lowercase();
                let size = request_headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map_or(0, |size| size.trim().parse::<usize>().unwrap());
                let mut request_body = vec![0; size];
                reader.read_exact(&mut request_body).unwrap();
                recorded.push(FixtureRequest {
                    line: request_line.trim_end().to_owned(),
                    headers: request_headers,
                    body: String::from_utf8(request_body).unwrap(),
                });

                write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            recorded
        });
        (client, server)
    }

    const OPEN: (&str, &str, &str) = ("200 OK", "Set-Cookie: JSESSIONID=fixture\r\n", "{}");
    const PROBE: &str = r#"{"success":true,"totalCount":1,"data":[{"term":"202710","subject":"CS","courseNumber":"3000","courseReferenceNumber":"10001"}]}"#;

    #[test]
    fn section_pages_distinguish_empty_results_from_malformed_or_failed_responses() {
        for json in [
            r#"{"success":true,"data":null}"#,
            r#"{"totalCount":0,"data":null}"#,
            r#"{"data":[]}"#,
        ] {
            assert!(parse_live_seats(json, "CS", "3000").unwrap().is_empty());
        }
        for json in [
            "",
            "null",
            "[]",
            "{}",
            "<html>Login</html>",
            r#"{"success":true}"#,
            r#"{"success":true,"data":{}}"#,
            r#"{"success":false,"data":[]}"#,
            r#"{"success":"true","data":[]}"#,
            r#"{"success":true,"totalCount":1,"data":null}"#,
            r#"{"success":true,"totalCount":1,"data":[]}"#,
            r#"{"totalCount":null,"data":[]}"#,
            r#"{"totalCount":"0","data":[]}"#,
            r#"{"totalCount":-1,"data":[]}"#,
            r#"{"totalCount":0.1,"data":[]}"#,
            r#"{"totalCount":9223372036854775807,"data":[]}"#,
            r#"{"data":[null]}"#,
            r#"{"data":[{}]}"#,
        ] {
            assert!(parse_live_seats(json, "CS", "3000").is_err(), "{json}");
        }
    }

    #[test]
    fn one_invalid_section_fails_the_whole_page_even_for_a_different_course() {
        let row = serde_json::json!({"courseReferenceNumber":"10001","subject":"CS","courseNumber":"3000"});
        for field in ["subject", "courseNumber", "courseReferenceNumber"] {
            let mut bad = row.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<catalog::BannerSection>(bad.clone()).is_err());
            for value in [
                serde_json::Value::Null,
                serde_json::json!("  "),
                serde_json::json!(42),
            ] {
                bad[field] = value;
                assert!(serde_json::from_value::<catalog::BannerSection>(bad.clone()).is_err());
            }
        }
        for fields in [
            serde_json::json!({"seatsAvailable": 1.5}),
            serde_json::json!({"waitCount": "0"}),
            serde_json::json!({"crossListCapacity": 2147483648_i64}),
            serde_json::json!({"enrollment": -2147483649_i64}),
            serde_json::json!({"creditHours": "4"}),
            serde_json::json!({"sectionAttributes": [{"description":"Missing code"}]}),
            serde_json::json!({"term": 202730}),
        ] {
            let mut bad = row.clone();
            bad["courseNumber"] = serde_json::json!("3000A");
            bad.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let page = serde_json::json!({"success": true, "data": [row, bad]});
            assert!(
                parse_live_seats(&page.to_string(), "CS", "3000").is_err(),
                "{fields}"
            );
        }
    }

    #[test]
    fn live_and_catalog_seats_agree_on_zero_null_and_decimal_counts() {
        let payload = r#"{"totalCount":2.0,"data":[
            {"subject":"CS","courseNumber":"3000","courseReferenceNumber":"1",
             "crossListCapacity":50.0,"maximumEnrollment":20,"crossListAvailable":0.0,
             "seatsAvailable":7,"waitCapacity":10.0,"waitCount":2.0,"waitAvailable":8.0},
            {"subject":"CS","courseNumber":"3000","courseReferenceNumber":"2",
             "crossListCapacity":null,"maximumEnrollment":20.0,"crossListAvailable":null,"seatsAvailable":-1.0}
        ]}"#;
        let seats = parse_live_seats(payload, "CS", "3000").unwrap();
        let page =
            SectionPage::decode(serde_json::from_str(payload).unwrap(), None, 0, 500).unwrap();
        let sections = catalog::make_sections(&page.rows, &HashMap::new());
        assert_eq!(seats.len(), 2);
        for (live, section) in seats.iter().zip(&sections) {
            assert_eq!(live.seat_capacity, section.seat_capacity);
            assert_eq!(live.seats_remaining, section.seats_remaining);
        }
        assert_eq!((seats[0].seat_capacity, seats[0].seats_remaining), (50, 0));
        assert_eq!((seats[1].seat_capacity, seats[1].seats_remaining), (20, -1));
        assert_eq!(
            (
                seats[0].waitlist_capacity,
                seats[0].waitlist_count,
                seats[0].waitlist_remaining
            ),
            (10, 2, 8)
        );
    }

    #[test]
    fn term_download_validates_the_probe_and_every_page_before_returning_sections() {
        for probe in [
            r#"{"success":false,"totalCount":0,"data":[]}"#,
            r#"{"success":true,"data":[]}"#,
            r#"{"totalCount":9223372036854775807,"data":[]}"#,
        ] {
            let (client, server) = tcp_fixture([OPEN, ("200 OK", "", probe)]);
            assert!(client.fetch_all_sections("202710").is_err());
            assert_eq!(server.join().unwrap().len(), 2);
        }
        for page in [
            r#"{"success":false,"data":[]}"#,
            r#"{"success":true,"data":[]}"#,
            r#"{"totalCount":1,"data":[{}]}"#,
            r#"{"totalCount":1,"data":[{"term":"202730","subject":"CS","courseNumber":"3000","courseReferenceNumber":"10001"}]}"#,
        ] {
            let (client, server) = tcp_fixture([OPEN, ("200 OK", "", PROBE), ("200 OK", "", page)]);
            assert!(client.fetch_all_sections("202710").is_err(), "{page}");
            assert_eq!(server.join().unwrap().len(), 3);
        }
    }

    #[test]
    fn switching_terms_uses_new_cookies_and_rejects_stale_sections_in_every_search() {
        let stale = ("200 OK", "", PROBE);
        let next = ("200 OK", "Set-Cookie: JSESSIONID=spring\r\n", "{}");
        let (client, server) =
            tcp_fixture([OPEN, stale, stale, next, stale, next, stale, next, stale]);
        assert_eq!(client.fetch_all_sections("202710").unwrap().len(), 1);
        assert!(client.live_seats("202730", "CS", "3000").is_err());
        let key = CourseKey::parse("CS 3000").unwrap();
        assert!(client.fetch_offered("202730", &[key]).is_err());
        assert!(client.fetch_all_sections("202730").is_err());
        let requests = server.join().unwrap();
        for request in &requests[1..3] {
            assert!(request.headers.contains("cookie: jsessionid=fixture"));
            assert!(request.line.contains("txt_term=202710&"));
        }
        for pair in requests[3..].as_chunks::<2>().0 {
            assert!(pair[0].body.starts_with("term=202730&"));
            assert!(!pair[0].headers.contains("cookie:"));
            assert!(pair[1].headers.contains("cookie: jsessionid=spring"));
            assert!(pair[1].line.contains("txt_term=202730&"));
        }
    }

    #[test]
    fn live_seats_page_past_prefix_matches_and_keep_the_first_copy_of_each_crn() {
        let mut rows = vec![
            serde_json::json!({
                "subject":"CS","courseNumber":"3000A","courseReferenceNumber":"99999"
            });
            499
        ];
        rows.push(serde_json::json!({
            "subject":"CS","courseNumber":"3000","courseReferenceNumber":"10001","seatsAvailable":3
        }));
        let first = serde_json::json!({"totalCount":502, "data":rows}).to_string();
        let last = r#"{"totalCount":502,"data":[
            {"subject":"CS","courseNumber":"3000","courseReferenceNumber":"10001","seatsAvailable":5},
            {"subject":"CS","courseNumber":"3000","courseReferenceNumber":"10002","seatsAvailable":1}
        ]}"#;
        let (client, server) = tcp_fixture([OPEN, ("200 OK", "", &first), ("200 OK", "", last)]);
        let seats = client.live_seats("202710", "CS", "3000").unwrap();
        assert_eq!(seats.len(), 2);
        assert_eq!(
            (seats[0].crn.as_str(), seats[0].seats_remaining),
            ("10001", 3)
        );
        assert_eq!(
            (seats[1].crn.as_str(), seats[1].seats_remaining),
            ("10002", 1)
        );
        let requests = server.join().unwrap();
        assert!(requests[1].line.contains("pageOffset=0&"));
        assert!(requests[2].line.contains("pageOffset=500&"));
        assert!(requests[2].headers.contains("cookie: jsessionid=fixture"));

        let (client, server) = tcp_fixture([
            OPEN,
            ("200 OK", "", &first),
            (
                "200 OK",
                "",
                r#"{"success":true,"totalCount":502,"data":null}"#,
            ),
        ]);
        assert!(client.live_seats("202710", "CS", "3000").is_err());
        assert_eq!(server.join().unwrap().len(), 3);
    }

    #[test]
    fn offering_history_propagates_a_failed_reset() {
        let (client, server) =
            tcp_fixture([OPEN, ("200 OK", "", PROBE), ("403 Forbidden", "", "")]);
        let keys = [
            CourseKey::parse("CS 3000").unwrap(),
            CourseKey::parse("CS 3001").unwrap(),
        ];
        assert_eq!(
            client.fetch_offered("202710", &keys).unwrap_err(),
            "HTTP 403"
        );
        let requests = server.join().unwrap();
        assert!(requests[2].line.contains("classSearch/resetDataForm"));
        assert!(requests[2].headers.contains("cookie: jsessionid=fixture"));
    }

    #[test]
    fn failed_reference_lists_are_not_partial_successes_or_absent_courses() {
        let invalid = (
            "200 OK",
            "",
            r#"[{"code":"CS","description":"Science"},{"code":"MATH"}]"#,
        );
        let (client, server) = tcp_fixture([invalid, invalid, invalid]);
        assert!(client.fetch_subjects("202710").is_err());
        assert!(client.fetch_terms(40).is_err());
        assert!(client
            .catalog_lists_course(&CourseKey::parse("CS 3000").unwrap(), "202710")
            .is_err());
        assert_eq!(server.join().unwrap().len(), 3);
    }

    #[test]
    fn course_refresh_reads_banner_endpoints_and_preserves_cached_optional_details() {
        let exchanges = [
            (
                "POST",
                "/term/search",
                "200 OK",
                "Set-Cookie: JSESSIONID=fixture\r\n",
                "{}",
            ),
            (
                "GET",
                "/searchResults/searchResults",
                "200 OK",
                "",
                r#"{"success":true,"data":[{"courseReferenceNumber":"12345","subject":"CS","courseNumber":"3000","enrollment":23,"seatsAvailable":7}]}"#,
            ),
            (
                "GET",
                "/searchResults/getFacultyMeetingTimes",
                "200 OK",
                "",
                r#"{"fmt":[{"faculty":[{"displayName":"Example, Alex","emailAddress":"alex@neu.edu"}]}]}"#,
            ),
            (
                "POST",
                "/searchResults/getRestrictions",
                "404 Not Found",
                "",
                "",
            ),
            (
                "POST",
                "/term/search",
                "200 OK",
                "Set-Cookie: JSESSIONID=fixture\r\n",
                "{}",
            ),
            (
                "GET",
                "/searchResults/searchResults",
                "200 OK",
                "",
                r#"{"success":true,"data":null}"#,
            ),
            (
                "POST",
                "/term/search",
                "200 OK",
                "Set-Cookie: JSESSIONID=fixture\r\n",
                "{}",
            ),
            (
                "GET",
                "/searchResults/searchResults",
                "200 OK",
                "",
                r#"{"success":true,"data":[{"term":"202710","courseReferenceNumber":"99999","subject":"CS","courseNumber":"3000"}]}"#,
            ),
        ];
        let (client, server) =
            tcp_fixture(exchanges.map(|(_, _, status, headers, body)| (status, headers, body)));
        let mut catalog: TermCatalog = serde_json::from_value(serde_json::json!({
            "version": 1,
            "term": {"code": "202730", "bannerDescription": "Spring"},
            "courses": [{"subject": "CS", "number": "3000", "title": "Example"}],
            "sections": [],
            "subjects": [], "attributes": [], "campuses": []
        }))
        .unwrap();
        let key = CourseKey::parse("CS 3000").unwrap();
        let mut section = section_shell("12345", 4, 30);
        section.description = Some("Cached description".into());
        section.restrictions = Some(Vec::new());
        catalog.sections.push(section);
        assert!(client.refresh_course(&mut catalog, &key, 1.0).unwrap());
        let section = &catalog.sections[0];
        assert_eq!(section.enrollment, 23);
        assert_eq!(section.seats_remaining, 7);
        assert_eq!(section.description.as_deref(), Some("Cached description"));
        assert_eq!(section.restrictions, Some(Vec::new()));
        assert_eq!(
            section.instructors.as_ref().unwrap()[0].email.as_deref(),
            Some("alex@neu.edu")
        );
        assert!(!client.refresh_course(&mut catalog, &key, 2.0).unwrap());
        assert!(client.refresh_course(&mut catalog, &key, 3.0).is_err());
        assert_eq!(catalog.sections_updated_at, 1.0);
        assert_eq!(catalog.sections[0].enrollment, 23);
        let recorded = server.join().unwrap();
        assert_eq!(recorded.len(), exchanges.len());
        for (request, (method, path, _, _, _)) in recorded.iter().zip(exchanges) {
            assert!(request
                .line
                .starts_with(&format!("{method} /StudentRegistrationSsb/ssb{path}")));
            assert_eq!(
                request.headers.contains("cookie: jsessionid=fixture"),
                path.ends_with("/searchResults")
            );
        }
    }

    #[test]
    fn open_session_and_term_list_call_sites_pin_endpoints_and_encoded_terms() {
        let responses = [
            ("200 OK", "Set-Cookie: JSESSIONID=fixture\r\n", "{}"),
            (
                "200 OK",
                "Content-Type: application/json\r\n",
                r#"[{"code":"CS","description":"Computer Science"}]"#,
            ),
            (
                "200 OK",
                "Content-Type: application/json\r\n",
                r#"[{"code":"BOS","description":"Boston"}]"#,
            ),
            (
                "200 OK",
                "Content-Type: application/json\r\n",
                r#"[{"code":"NU","description":"NUpath"}]"#,
            ),
        ];
        let (client, server) = tcp_fixture(responses);

        let hostile_term = "2027&x=1";
        let session = client.open_session(hostile_term).unwrap();
        assert_eq!(session, "JSESSIONID=fixture");

        let subjects = client.fetch_subjects(hostile_term).unwrap();
        assert_eq!(subjects.len(), 1);
        assert_eq!(subjects[0].code, "CS");
        assert_eq!(subjects[0].name, "Computer Science");

        let campuses = client.fetch_campuses(hostile_term).unwrap();
        assert_eq!(campuses.len(), 1);
        assert_eq!(campuses[0].code, "BOS");
        assert_eq!(campuses[0].name, "Boston");

        let attributes = client.fetch_attributes(hostile_term).unwrap();
        assert_eq!(attributes.len(), 1);
        assert_eq!(attributes[0].code, "NU");
        assert_eq!(attributes[0].name, "NUpath");

        let recorded = server.join().unwrap();
        assert_eq!(recorded.len(), 4);
        assert_eq!(
            recorded[0].line,
            "POST /StudentRegistrationSsb/ssb/term/search?mode=search HTTP/1.1"
        );
        assert_eq!(
            recorded[0].body,
            "term=2027%26x%3D1&studyPath=&studyPathText=&startDatepicker=&endDatepicker="
        );
        assert_eq!(
            recorded[1].line,
            "GET /StudentRegistrationSsb/ssb/classSearch/get_subject?searchTerm=&term=2027%26x%3D1&offset=1&max=900 HTTP/1.1"
        );
        assert_eq!(recorded[1].body, "");
        assert_eq!(
            recorded[2].line,
            "GET /StudentRegistrationSsb/ssb/classSearch/get_campus?searchTerm=&term=2027%26x%3D1&offset=1&max=200 HTTP/1.1"
        );
        assert_eq!(recorded[2].body, "");
        assert_eq!(
            recorded[3].line,
            "GET /StudentRegistrationSsb/ssb/classSearch/get_attribute?searchTerm=&term=2027%26x%3D1&offset=1&max=500 HTTP/1.1"
        );
        assert_eq!(recorded[3].body, "");
    }

    #[test]
    fn live_course_search_keeps_only_exact_matches_and_full_counts() {
        let key = CourseKey::parse("CS 3000").unwrap();
        let page = serde_json::json!({
            "success": true,
            "data": [
                {"courseReferenceNumber":"12345","subject":"CS","courseNumber":"3000",
                 "crossListCapacity":50.0,"crossListCount":43,"crossListAvailable":7,
                 "maximumEnrollment":25,"enrollment":21,"seatsAvailable":4,
                 "waitCapacity":12,"waitCount":2,"waitAvailable":10},
                {"courseReferenceNumber":"23456","subject":"CS","courseNumber":"3000A"},
                {"courseReferenceNumber":"34567","subject":"MATH","courseNumber":"3000"}
            ]
        });
        let rows: Vec<_> = SectionPage::decode(page, None, 0, 500)
            .unwrap()
            .for_course(&key)
            .collect();
        let sections = catalog::make_sections(&rows, &HashMap::new());
        assert_eq!(sections.len(), 1);
        let section = &sections[0];
        assert_eq!(
            (
                section.seat_capacity,
                section.enrollment,
                section.seats_remaining
            ),
            (50, 43, 7)
        );
        assert_eq!(
            (
                section.waitlist_capacity,
                section.waitlist_count,
                section.waitlist_remaining
            ),
            (12, 2, 10)
        );
        assert!(parse_live_seats(r#"{"success":false,"data":[]}"#, "CS", "3000").is_err());
        assert!(
            parse_live_seats(r#"{"success":true,"data":null}"#, "CS", "3000")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn faculty_details_deduplicate_sort_and_keep_only_institutional_email() {
        let faculty = faculty_instructors(r#"{"fmt":[{"faculty":[
            {"displayName":"Example, Assistant","emailAddress":"assistant@example.org"},
            {"displayName":"Example, Primary","primaryIndicator":true,"emailAddress":"primary@NEU.EDU"},
            {"displayName":"Example, Primary","emailAddress":"duplicate@northeastern.edu"},
            {"displayName":"Example, Third","emailAddress":"third@northeastern.edu"},
            {"displayName":"Example, Fourth","emailAddress":"fourth@northeastern.edu.example.org"}
        ]}]}"#).unwrap();
        assert_eq!(faculty.len(), 4);
        assert!(faculty[0].primary);
        assert_eq!(faculty[0].email.as_deref(), Some("primary@NEU.EDU"));
        assert_eq!(faculty[1].email, None);
        assert_eq!(faculty[2].email.as_deref(), Some("third@northeastern.edu"));
        assert_eq!(faculty[3].email, None);
        assert!(faculty_instructors("<html>Unavailable</html>").is_err());
        assert!(faculty_instructors(r#"{"fmt":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn live_seat_json_keeps_exact_course() {
        let json = r#"{"success":true,"totalCount":2,"data":[
            {"courseReferenceNumber":"12345","subject":"CS","courseNumber":"3000","seatsAvailable":3,"waitAvailable":1,"maximumEnrollment":40},
            {"courseReferenceNumber":"99999","subject":"CS","courseNumber":"3001","seatsAvailable":8,"waitAvailable":0,"maximumEnrollment":30}
        ]}"#;
        let seats = parse_live_seats(json, "CS", "3000").unwrap();
        assert_eq!(seats.len(), 1);
        assert_eq!(seats[0].crn, "12345");
        assert_eq!(seats[0].seats_remaining, 3);
        assert_eq!(seats[0].waitlist_remaining, 1);
        assert_eq!(seats[0].seat_capacity, 40);
    }

    #[test]
    fn live_seat_json_reads_the_waitlist_fields() {
        let json = r#"{"success":true,"data":[
            {"courseReferenceNumber":"39766","subject":"INAM","courseNumber":"1925","seatsAvailable":0,"maximumEnrollment":15,"waitCapacity":10,"waitCount":7,"waitAvailable":3},
            {"courseReferenceNumber":"40000","subject":"INAM","courseNumber":"1925","seatsAvailable":2,"maximumEnrollment":15}
        ]}"#;
        let seats = parse_live_seats(json, "INAM", "1925").unwrap();
        assert_eq!(
            (seats[0].waitlist_count, seats[0].waitlist_capacity),
            (7, 10)
        );
        assert_eq!(
            (seats[1].waitlist_count, seats[1].waitlist_capacity),
            (0, 0)
        );
    }

    #[test]
    #[ignore = "contacts nubanner.neu.edu"]
    fn live_cs3000_when_banner_is_up() {
        let seats = super::BannerClient::default()
            .live_seats("202710", "CS", "3000")
            .expect("banner");
        assert!(!seats.is_empty(), "expected Fall 2026 CS 3000 sections");
    }

    #[test]
    fn null_data_is_an_empty_list() {
        let seats = parse_live_seats(
            r#"{"success":true,"totalCount":0,"data":null}"#,
            "CS",
            "3000",
        )
        .unwrap();
        assert!(seats.is_empty());
    }

    #[test]
    fn retry_loop_stops_on_success_or_a_permanent_http_error() {
        for (last, expected) in [(200, "ok"), (304, "HTTP 304"), (403, "HTTP 403")] {
            let mut responses = [429, 503, last].into_iter();
            let mut sleeps = Vec::new();
            let result = super::perform_with_backoff(
                || {
                    let code = responses.next().expect("unexpected retry");
                    let response = ureq::Response::new(code, "fixture", "ok").unwrap();
                    super::classify(if code >= 400 {
                        Err(ureq::Error::Status(code, response))
                    } else {
                        Ok(response)
                    })
                },
                || 0.25,
                |duration| sleeps.push(duration.as_millis()),
            );
            assert_eq!(
                result
                    .map(|response| response.body)
                    .unwrap_or_else(|error| error),
                expected
            );
            assert_eq!(sleeps, [1250, 2250]);
        }
    }

    #[test]
    fn retry_budget_includes_body_errors_and_returns_the_last_failure_without_sleeping() {
        let mut attempts = 0;
        let mut sleeps = Vec::new();
        let result = super::perform_with_backoff(
            || {
                attempts += 1;
                super::classify(match attempts {
                    1 => "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort".parse(),
                    2 => "not an HTTP response".parse(),
                    3 => Err(ureq::Error::Status(
                        429,
                        ureq::Response::new(429, "Busy", "").unwrap(),
                    )),
                    4 => Err(ureq::Error::Status(
                        502,
                        ureq::Response::new(502, "Gateway", "").unwrap(),
                    )),
                    _ => panic!("unexpected retry"),
                })
            },
            || 0.0,
            |duration| sleeps.push(duration.as_secs()),
        );
        assert_eq!(attempts, 4);
        assert_eq!(sleeps, [1, 2, 4]);
        assert_eq!(result.err().as_deref(), Some("HTTP 502"));
    }

    #[test]
    fn sessions_need_a_nonempty_cookie_and_drop_cookie_attributes() {
        let (client, server) = tcp_fixture([
            ("200 OK", "", ""),
            (
                "200 OK",
                "Set-Cookie: invalid\r\nSet-Cookie: name=; Path=/\r\n",
                "",
            ),
            (
                "200 OK",
                "Set-Cookie: one=a=b; Path=/\r\nSet-Cookie: two=c; HttpOnly\r\n",
                "",
            ),
        ]);
        assert!(client.open_session("202710").is_err());
        assert!(client.open_session("202710").is_err());
        assert_eq!(client.open_session("202710").unwrap(), "one=a=b; two=c");
        assert_eq!(server.join().unwrap().len(), 3);
    }

    #[test]
    fn backoff_doubles_and_stops_after_four_attempts() {
        let (sleep, next) = super::backoff(1, 1.0, 0.25).unwrap();
        assert!((sleep - 1.25).abs() < 1e-9);
        assert!((next - 2.0).abs() < 1e-9);
        let (sleep, next) = super::backoff(2, 2.0, 0.0).unwrap();
        assert!((sleep - 2.0).abs() < 1e-9);
        assert!((next - 4.0).abs() < 1e-9);
        let (sleep, next) = super::backoff(3, 16.0, 0.5).unwrap();
        assert!((sleep - 16.5).abs() < 1e-9);
        assert!((next - 20.0).abs() < 1e-9);
        assert!(super::backoff(4, 20.0, 0.1).is_none());
        assert!(super::backoff(0, 1.0, 0.0).is_none());
        assert_eq!(super::backoff(1, 1.0, -1.0), Some((1.0, 2.0)));
        let (sleep, _) = super::backoff(1, 1.0, 9.0).unwrap();
        assert!((sleep - 1.5).abs() < 1e-9);
    }

    #[test]
    fn session_pages_assign_one_stream_per_cookie() {
        let pages = super::session_pages(10, 4);
        assert_eq!(
            pages,
            vec![vec![0, 4, 8], vec![1, 5, 9], vec![2, 6], vec![3, 7]]
        );
        assert_eq!(super::session_pages(2, 4).len(), 2);
        assert!(super::session_pages(0, 4).is_empty());
        assert_eq!(super::session_pages(3, 0), vec![vec![0, 1, 2]]);
    }

    #[test]
    fn only_429_and_5xx_are_retried() {
        assert!(super::should_retry_status(429));
        assert!(super::should_retry_status(500));
        assert!(super::should_retry_status(503));
        assert!(!super::should_retry_status(404));
        assert!(!super::should_retry_status(400));
        assert!(!super::should_retry_status(200));
    }

    #[test]
    fn section_requests_percent_encode_term_and_crn() {
        let ssb = "https://x.test/ssb/";
        assert_eq!(
            faculty_url(ssb, "202710", "12345"),
            "https://x.test/ssb/searchResults/getFacultyMeetingTimes?term=202710&courseReferenceNumber=12345"
        );
        assert_eq!(
            faculty_url(ssb, "2027&x=1", "1 2#3"),
            "https://x.test/ssb/searchResults/getFacultyMeetingTimes?term=2027%26x%3D1&courseReferenceNumber=1%202%233"
        );
        assert_eq!(
            section_form_body("202710", "12345"),
            "term=202710&courseReferenceNumber=12345"
        );
        assert_eq!(
            section_form_body("a&b=c", "9\u{e9}&term=1"),
            "term=a%26b%3Dc&courseReferenceNumber=9%C3%A9%26term%3D1"
        );
    }

    #[test]
    fn section_parameters_encode_literals_once_for_get_and_post() {
        let term = "fall/27?x=+%20";
        let crn = "A&B#9 \u{e9}%2F";
        let params = "term=fall%2F27%3Fx%3D%2B%2520&courseReferenceNumber=A%26B%239%20%C3%A9%252F";
        assert_eq!(section_form_body(term, crn), params);
        assert_eq!(
            faculty_url("https://x.test/ssb/", term, crn),
            format!("https://x.test/ssb/searchResults/getFacultyMeetingTimes?{params}")
        );
    }

    #[test]
    fn search_url_percent_encodes_term_subject_and_number() {
        let plain = search_url(
            "https://x.test/ssb/",
            "202710",
            Some("CS"),
            Some("3500"),
            0,
            20,
        );
        assert_eq!(
            plain,
            "https://x.test/ssb/searchResults/searchResults?txt_term=202710&pageOffset=0&pageMaxSize=20&sortColumn=subjectDescription&sortDirection=asc&txt_subject=CS&txt_courseNumber=3500"
        );
        let hostile = search_url(
            "https://x.test/ssb/",
            "2027 10",
            Some("C&S"),
            Some("35#0"),
            0,
            20,
        );
        assert!(hostile.contains("txt_term=2027%2010&"));
        assert!(hostile.ends_with("&txt_subject=C%26S&txt_courseNumber=35%230"));
        assert_eq!(hostile.matches('&').count(), plain.matches('&').count());
        let none = search_url("https://x.test/ssb/", "202710", None, None, 0, 20);
        assert!(!none.contains("txt_subject") && !none.contains("txt_courseNumber"));
    }

    #[test]
    fn term_list_url_percent_encodes_term() {
        let ssb = "https://x.test/ssb/";
        assert_eq!(
            term_list_url(ssb, "get_subject", "202710", 900),
            "https://x.test/ssb/classSearch/get_subject?searchTerm=&term=202710&offset=1&max=900"
        );
        let hostile = term_list_url(ssb, "get_subject", "2027&x=1", 900);
        assert_eq!(
            hostile,
            "https://x.test/ssb/classSearch/get_subject?searchTerm=&term=2027%26x%3D1&offset=1&max=900"
        );
        assert_eq!(
            term_list_url(ssb, "get_campus", "2027 10", 200),
            "https://x.test/ssb/classSearch/get_campus?searchTerm=&term=2027%2010&offset=1&max=200"
        );
        assert_eq!(
            term_list_url(ssb, "get_attribute", "2027/fall", 500),
            "https://x.test/ssb/classSearch/get_attribute?searchTerm=&term=2027%2Ffall&offset=1&max=500"
        );
    }

    #[test]
    fn session_form_body_percent_encodes_term() {
        let plain = session_form_body("202710");
        assert_eq!(
            plain,
            "term=202710&studyPath=&studyPathText=&startDatepicker=&endDatepicker="
        );
        let hostile = session_form_body("2027&x=1");
        assert_eq!(
            hostile,
            "term=2027%26x%3D1&studyPath=&studyPathText=&startDatepicker=&endDatepicker="
        );
        assert_eq!(hostile.matches('&').count(), plain.matches('&').count());
        assert_eq!(
            session_form_body("2027 10"),
            "term=2027%2010&studyPath=&studyPathText=&startDatepicker=&endDatepicker="
        );
    }

    #[test]
    fn catalog_urls_keep_a_single_slash() {
        assert_eq!(
            super::join_url("https://catalog.northeastern.edu", "undergraduate/computer-information-science/computer-science/bscs/"),
            "https://catalog.northeastern.edu/undergraduate/computer-information-science/computer-science/bscs/"
        );
        assert_eq!(
            super::join_url("https://catalog.northeastern.edu/", "/undergraduate/foo/"),
            "https://catalog.northeastern.edu/undergraduate/foo/"
        );
        assert_eq!(
            super::join_url("https://catalog.northeastern.edu", "https://example.edu/x"),
            "https://example.edu/x"
        );
        assert!(!super::DEFAULT_CATALOG_PATH.contains("computer-science-bs"));
        assert!(super::DEFAULT_CATALOG_PATH.ends_with("bscs/"));
    }

    #[test]
    fn live_counts_replace_the_snapshot_and_drop_missing_crns() {
        let snapshot = vec![section_shell("12726", 0, 40), section_shell("99999", 2, 30)];
        let watched = vec![
            (
                "12726".into(),
                CourseKey {
                    subject: "CS".into(),
                    number: "3000".into(),
                },
            ),
            (
                "99999".into(),
                CourseKey {
                    subject: "CS".into(),
                    number: "3000".into(),
                },
            ),
        ];
        let seats = vec![LiveSeat {
            crn: "12726".into(),
            seats_remaining: 4,
            waitlist_remaining: 1,
            waitlist_count: 3,
            waitlist_capacity: 10,
            seat_capacity: 42,
        }];
        let updated = super::sections_with_live_seats(&snapshot, &watched, &seats);
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].crn, "12726");
        assert_eq!(updated[0].seats_remaining, 4);
        assert_eq!(updated[0].waitlist_remaining, 1);
        assert_eq!(updated[0].seat_capacity, 42);
        assert_eq!(updated[0].waitlist_count, 3);
        assert_eq!(updated[0].waitlist_capacity, 10);
        assert!(!updated[0].is_open());
        assert_eq!(updated[0].subject, "CS");
        assert_eq!(updated[0].section_number, "01");

        let mut unrelated = snapshot;
        unrelated[0].subject = "MATH".into();
        for rows in [&unrelated[..], &[]] {
            let updated = super::sections_with_live_seats(rows, &watched, &seats);
            assert_eq!(updated[0].subject, "CS");
            assert!(updated[0].section_number.is_empty());
            assert_eq!(updated[0].seats_remaining, 4);
        }
    }

    #[test]
    #[ignore = "contacts catalog.northeastern.edu"]
    fn live_bscs_page_parses_requirements() {
        let client = super::BannerClient {
            base: "https://catalog.northeastern.edu".into(),
        };
        let html = client.get(super::DEFAULT_CATALOG_PATH).expect("catalog");
        let program = CatalogProgram {
            title: "Computer Science, BSCS (Boston)".into(),
            path: super::DEFAULT_CATALOG_PATH.into(),
        };
        let requirements = crate::program_parser::requirements_from_html(
            &html,
            CatalogYear::containing(2026, 10),
            program,
        )
        .expect("requirements");
        assert!(requirements
            .sections
            .iter()
            .any(|section| !section.groups.is_empty()));
    }

    fn section_shell(crn: &str, seats: i32, capacity: i32) -> CourseSection {
        CourseSection {
            crn: crn.into(),
            subject: "CS".into(),
            number: "3000".into(),
            title: String::new(),
            section_number: "01".into(),
            part_of_term: String::new(),
            seat_capacity: capacity,
            seats_remaining: seats,
            enrollment: 0,
            waitlist_capacity: 0,
            waitlist_count: 0,
            waitlist_remaining: 0,
            class_type: "Lecture".into(),
            honors: false,
            campus: "Boston".into(),
            instruction_method: None,
            meetings: Vec::new(),
            instructors: None,
            cross_list_crns: Vec::new(),
            attributes: Vec::new(),
            description: None,
            prereqs: None,
            coreqs: None,
            credit_hours: None,
            credit_hour_low: None,
            credit_hour_high: None,
            credit_hour_indicator: None,
            restrictions: None,
        }
    }

    #[test]
    fn parses_course_attributes_and_fees() {
        let attr_html = "<table><tr><td>Attribute</td><td>Description</td></tr><tr><td>NDDI</td><td>Differences and Diversity</td></tr><tr><td>WI</td><td>Writing Intensive</td></tr></table>";
        let attrs = super::course_attributes(attr_html);
        assert_eq!(
            attrs,
            vec!["Differences and Diversity", "Writing Intensive"]
        );

        let no_attr_html = "<p>No Attribute information available.</p>";
        assert!(super::course_attributes(no_attr_html).is_empty());

        let fee_html = "<table><tr><td>Fee Type</td><td>Amount</td></tr><tr><td>Lab Fee</td><td>$75.00</td></tr></table>";
        let fees = super::course_fees(fee_html);
        assert_eq!(fees.len(), 1);
        assert_eq!(fees[0].description, "Lab Fee");
        assert_eq!(fees[0].amount.as_deref(), Some("$75.00"));

        let no_fee_html = "<div>No fee information available for this course.</div>";
        assert!(super::course_fees(no_fee_html).is_empty());
    }

    #[test]
    fn description_strips_html_and_empty_notices() {
        assert_eq!(
            super::description("<p>Covers <b>recursion</b> and data structures.</p>"),
            "Covers recursion and data structures."
        );
        assert_eq!(
            super::description("<p>No course description available.</p>"),
            ""
        );
        assert_eq!(super::description("   No description available   "), "");
    }

    #[test]
    fn empty_restrictions_container_is_loaded_but_errors_stay_unknown() {
        for html in [
            r#"<section aria-labelledby="restrictions"></section>"#,
            "<section class='detail' aria-labelledby='restrictions'>\n<br></section>",
        ] {
            assert_eq!(super::enrollment_restrictions(html), Some(vec![]));
        }
        for html in [
            "",
            "<section aria-labelledby='fees'></section>",
            "<section aria-labelledby='restrictions'>Service unavailable</section>",
            "<html><h1>Request failed</h1></html>",
        ] {
            assert_eq!(super::enrollment_restrictions(html), None);
        }
    }

    #[test]
    fn restrictions_parses_headings_and_empty_notices() {
        let html = "<p>Must be enrolled in one of the following Levels:</p><p>Graduate</p><p>Cannot be enrolled in one of the following Colleges:</p><p>College of Professional Studies</p>";
        let r = super::enrollment_restrictions(html).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].kind, RestrictionKind::Must);
        assert_eq!(r[0].category, "Levels");
        assert_eq!(r[0].values, vec!["Graduate"]);
        assert_eq!(r[1].kind, RestrictionKind::Cannot);
        assert_eq!(r[1].category, "Colleges");
        assert_eq!(r[1].values, vec!["College of Professional Studies"]);

        let no_restrictions = "<div>No restriction information available.</div>";
        assert_eq!(
            super::enrollment_restrictions(no_restrictions),
            Some(vec![])
        );

        let not_restrictions = "<div>Welcome to Northeastern</div>";
        assert_eq!(super::enrollment_restrictions(not_restrictions), None);
    }

    #[test]
    fn catalog_page_url_builds_expected_endpoint() {
        let key = CourseKey {
            subject: "CS".into(),
            number: "2500".into(),
        };
        let url = BannerClient::catalog_page_url("202710", &key);
        assert_eq!(
            url,
            "https://bnrordsp.neu.edu/ssb-prod/bwckctlg.p_disp_course_detail?cat_term_in=202710&subj_code_in=CS&crse_numb_in=2500"
        );
    }
}
