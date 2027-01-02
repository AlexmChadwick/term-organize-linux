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

fn coerce_section_ints(value: &mut serde_json::Value) {
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    for key in [
        "maximumEnrollment",
        "enrollment",
        "seatsAvailable",
        "waitCapacity",
        "waitCount",
        "waitAvailable",
        "crossListCapacity",
        "crossListCount",
        "crossListAvailable",
    ] {
        if let Some(number) = obj.get(key).and_then(|v| v.as_f64()) {
            // Banner also sends whole counts as 2.0. Leave fractions for
            // deserialization to reject instead of rounding away a queue.
            if number.fract() == 0.0 {
                obj.insert(key.to_string(), serde_json::json!(number as i64));
            }
        }
    }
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
    if page_count == 0 {
        return Vec::new();
    }
    let sessions = parallelism.max(1).min(page_count);
    let mut pages = vec![Vec::new(); sessions];
    for page in 0..page_count {
        pages[page % sessions].push(page);
    }
    pages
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

const OTHER_HOST_REFUSED: &str = "a redirect to another site was refused";

/// An agent that can only look up the host in `url`. Redirects within that site
/// are followed, and a redirect to any other host fails before it is contacted.
fn same_host_agent(url: &str) -> ureq::Agent {
    let host = ureq::get(url)
        .request_url()
        .map(|parsed| parsed.host().to_owned())
        .unwrap_or_default();
    ureq::AgentBuilder::new()
        .resolver(move |netloc: &str| {
            // ureq passes `host:port`.
            if netloc.rsplit_once(':').map(|(name, _)| name) != Some(host.as_str()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    OTHER_HOST_REFUSED,
                ));
            }
            std::net::ToSocketAddrs::to_socket_addrs(netloc).map(Iterator::collect)
        })
        .build()
}

fn left_requested_host(error: &ureq::Error) -> bool {
    error.kind() == ureq::ErrorKind::Dns
        && std::error::Error::source(error)
            .and_then(|source| source.downcast_ref::<std::io::Error>())
            .is_some_and(|source| source.kind() == std::io::ErrorKind::PermissionDenied)
}

enum Attempt {
    Ready(Box<ureq::Response>),
    Retry(String),
    Stop(String),
}

fn classify(result: Result<ureq::Response, ureq::Error>) -> Attempt {
    match result {
        Ok(response) => Attempt::Ready(Box::new(response)),
        Err(ureq::Error::Status(code, _)) if !should_retry_status(code) => {
            Attempt::Stop(format!("HTTP {code}"))
        }
        Err(error) if left_requested_host(&error) => Attempt::Stop(OTHER_HOST_REFUSED.into()),
        Err(error) => Attempt::Retry(error.to_string()),
    }
}

/// Runs a request, retrying 429, 5xx, and transport errors. Other HTTP statuses return immediately.
fn perform(build: impl Fn() -> Attempt) -> Result<ureq::Response, String> {
    let mut delay = 1.0;
    let mut last = String::from("Banner request failed");
    for attempt in 1..=MAX_ATTEMPTS {
        match build() {
            Attempt::Ready(response) => return Ok(*response),
            Attempt::Stop(message) => return Err(message),
            Attempt::Retry(message) => last = message,
        }
        if let Some((sleep_for, next)) = backoff(attempt, delay, jitter_seconds()) {
            std::thread::sleep(std::time::Duration::from_secs_f64(sleep_for));
            delay = next;
        }
    }
    Err(last)
}

fn sections_of(value: &serde_json::Value) -> Result<Vec<crate::catalog::BannerSection>, String> {
    let rows = value
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    let mut sections = Vec::new();
    for mut row in rows {
        coerce_section_ints(&mut row);
        sections.push(serde_json::from_value(row).map_err(|e| e.to_string())?);
    }
    Ok(sections)
}

/// Banner's total includes nearby course numbers. Validate the complete search
/// before filtering it to the exact course that was requested.
#[derive(Default)]
struct CoursePages {
    total: Option<usize>,
    crns: HashSet<String>,
}

impl CoursePages {
    fn read(
        &mut self,
        page: &serde_json::Value,
        term: Option<&str>,
        key: &CourseKey,
        page_size: usize,
    ) -> Result<Vec<BannerSection>, String> {
        let success = page.get("success");
        if success.is_some_and(|flag| flag.as_bool() != Some(true)) {
            return Err("Banner did not return a successful section search".into());
        }
        if let Some(value) = page.get("totalCount") {
            let total = value
                .as_u64()
                .filter(|&n| n <= i32::MAX as u64)
                .ok_or("Banner returned an invalid section total")?
                as usize;
            if self.total.is_some_and(|expected| expected != total) {
                return Err("Banner changed the section total during a search".into());
            }
            self.total = Some(total);
        }
        let rows = match page.get("data") {
            Some(serde_json::Value::Array(rows)) => rows.as_slice(),
            Some(serde_json::Value::Null) if success.is_some() => &[],
            _ => return Err("Banner did not return a section list".into()),
        };
        let complete = match self.total {
            Some(total) => total
                .checked_sub(self.crns.len())
                .is_some_and(|remaining| rows.len() == remaining.min(page_size)),
            None => rows.len() < page_size,
        };
        if !complete {
            return Err("Banner returned an inconsistent section list".into());
        }
        if let Some(term) = term {
            if rows.iter().any(|row| {
                row.get("term")
                    .is_some_and(|value| value.as_str() != Some(term))
            }) {
                return Err("Banner returned sections for a different term".into());
            }
        }
        let mut sections = Vec::new();
        for row in sections_of(page)? {
            if row.subject.trim().is_empty()
                || row.course_number.trim().is_empty()
                || row.course_reference_number.trim().is_empty()
            {
                return Err("Banner returned a section without a course or CRN".into());
            }
            if !self.crns.insert(row.course_reference_number.clone()) {
                return Err("Banner repeated a CRN in its section list".into());
            }
            if row.subject == key.subject && row.course_number == key.number {
                sections.push(row);
            }
        }
        Ok(sections)
    }
}

fn course_sections(
    page: &serde_json::Value,
    key: &CourseKey,
) -> Result<Vec<BannerSection>, String> {
    CoursePages::default().read(page, None, key, usize::MAX)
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

/// The page to load for a catalog path or a pasted catalog address. Any other
/// site is refused, so requirements only ever come from the university catalog.
pub fn requirements_url(path: &str) -> Result<String, String> {
    const HOST: &str = "catalog.northeastern.edu";
    let path = path.trim();
    let Some((_, rest)) = path.split_once("://") else {
        return Ok(join_url(&format!("https://{HOST}"), path));
    };
    let (host, page) = rest.split_once('/').unwrap_or((rest, ""));
    if !host.eq_ignore_ascii_case(HOST) {
        return Err(format!("only pages on {HOST} can be loaded"));
    }
    Ok(format!("https://{HOST}/{page}"))
}

impl BannerClient {
    pub fn get(&self, path: &str) -> Result<String, String> {
        let url = join_url(&self.base, path);
        perform(|| {
            classify(
                same_host_agent(&url)
                    .get(&url)
                    .timeout(std::time::Duration::from_secs(20))
                    .call(),
            )
        })?
        .into_string()
        .map_err(|e| e.to_string())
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
    /// Propagate failures so callers can keep the last successful check.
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
        live_counts(self.fetch_course_sections(term, &key)?)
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
                if !seen.insert(seat.crn.clone()) {
                    return Err("Banner returned the same CRN for multiple courses".into());
                }
                all.push(seat);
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
        let body = self.get(&url)?;
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&body).map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let code = row.get("code").and_then(|v| v.as_str())?.to_string();
                let description = crate::html::decode_entities(
                    row.get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                );
                Some(Term {
                    code,
                    banner_description: description,
                })
            })
            .collect())
    }

    pub fn open_session(&self, term: &str) -> Result<String, String> {
        let url = format!("{}term/search?mode=search", self.ssb());
        let body = session_form_body(term);
        let opened = perform(|| {
            classify(
                same_host_agent(&url)
                    .post(&url)
                    .set(
                        "Content-Type",
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .timeout(std::time::Duration::from_secs(30))
                    .send_string(&body),
            )
        })?;
        let cookie = opened
            .all("set-cookie")
            .into_iter()
            .filter_map(|header| header.split(';').next().map(str::trim))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        let _ = opened.into_string();
        if cookie.is_empty() {
            Err("Banner did not start a search session".into())
        } else {
            Ok(cookie)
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
        let cookie = cookie.to_string();
        let body = perform(|| {
            classify(
                same_host_agent(&url)
                    .get(&url)
                    .set("Cookie", &cookie)
                    .timeout(std::time::Duration::from_secs(40))
                    .call(),
            )
        })?
        .into_string()
        .map_err(|e| e.to_string())?;
        serde_json::from_str(&body).map_err(|e| e.to_string())
    }

    /// Every section in a term. A one-row probe reads `totalCount`, then up to
    /// `SECTION_PARALLELISM` sessions each walk their own pages (`page % sessions`).
    pub fn fetch_all_sections(
        &self,
        term: &str,
    ) -> Result<Vec<crate::catalog::BannerSection>, String> {
        let first = self.open_session(term)?;
        let probe = self.search_page(&first, term, None, None, 0, 1)?;
        let total = probe
            .get("totalCount")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if total <= 0 {
            return Ok(vec![]);
        }
        let page_size = 500i64;
        let page_count = ((total + page_size - 1) / page_size) as usize;
        let slots = session_pages(page_count, SECTION_PARALLELISM);
        let mut cookies = Vec::with_capacity(slots.len());
        cookies.push(first);
        for _ in 1..slots.len() {
            cookies.push(self.open_session(term)?);
        }
        let mut by_page: Vec<Vec<crate::catalog::BannerSection>> = vec![Vec::new(); page_count];
        std::thread::scope(|scope| -> Result<(), String> {
            let mut joins = Vec::new();
            for (cookie, pages) in cookies.into_iter().zip(slots) {
                let client = self.clone();
                let term = term.to_string();
                joins.push(scope.spawn(
                    move || -> Result<Vec<(usize, Vec<crate::catalog::BannerSection>)>, String> {
                        let mut found = Vec::new();
                        for page in pages {
                            let value = client.search_page(
                                &cookie,
                                &term,
                                None,
                                None,
                                (page as i64 * page_size) as i32,
                                page_size as i32,
                            )?;
                            found.push((page, sections_of(&value)?));
                        }
                        Ok(found)
                    },
                ));
            }
            for join in joins {
                let part = join
                    .join()
                    .map_err(|_| String::from("A section fetch stopped."))??;
                for (page, sections) in part {
                    if page < by_page.len() {
                        by_page[page] = sections;
                    }
                }
            }
            Ok(())
        })?;
        let mut all = Vec::new();
        let mut seen = HashSet::new();
        for sections in by_page {
            for section in sections {
                if seen.insert(section.course_reference_number.clone()) {
                    all.push(section);
                }
            }
        }
        Ok(all)
    }

    /// Fetch every section returned for one exact course number.
    pub fn fetch_course_sections(
        &self,
        term: &str,
        key: &CourseKey,
    ) -> Result<Vec<crate::catalog::BannerSection>, String> {
        self.fetch_course_pages(term, key, 500)
    }

    fn fetch_course_pages(
        &self,
        term: &str,
        key: &CourseKey,
        page_size: i32,
    ) -> Result<Vec<BannerSection>, String> {
        let cookie = self.open_session(term)?;
        let mut pages = CoursePages::default();
        let mut sections = Vec::new();
        loop {
            let page = self.search_page(
                &cookie,
                term,
                Some(&key.subject),
                Some(&key.number),
                pages.crns.len() as i32,
                page_size,
            )?;
            sections.extend(pages.read(&page, Some(term), key, page_size as usize)?);
            if pages.total.is_none_or(|total| pages.crns.len() == total) {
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
                let _ = perform(|| {
                    classify(
                        same_host_agent(&url)
                            .post(&url)
                            .set("Cookie", &cookie)
                            .timeout(std::time::Duration::from_secs(20))
                            .call(),
                    )
                });
            }
            let page =
                self.search_page(&cookie, term, Some(&key.subject), Some(&key.number), 0, 20)?;
            let rows = page.get("data").and_then(|d| d.as_array());
            let hit = rows.is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.get("subject").and_then(|v| v.as_str()) == Some(key.subject.as_str())
                        && row.get("courseNumber").and_then(|v| v.as_str())
                            == Some(key.number.as_str())
                })
            });
            if hit {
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
        let body = self.get(&url)?;
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let items: Vec<(String, String)> = rows
            .into_iter()
            .filter_map(|row| {
                Some((
                    row.get("code")?.as_str()?.to_string(),
                    row.get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                ))
            })
            .collect();
        Ok(catalog_lists(&items, course))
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

    fn code_list(&self, url: &str) -> Result<Vec<(String, String)>, String> {
        let body = self.get(url)?;
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&body).map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                Some((
                    row.get("code")?.as_str()?.to_string(),
                    crate::html::decode_entities(
                        row.get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or(""),
                    )
                    .trim()
                    .to_string(),
                ))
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
                same_host_agent(&url)
                    .post(&url)
                    .set(
                        "Content-Type",
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .timeout(std::time::Duration::from_secs(25))
                    .send_string(&body),
            )
        })?
        .into_string()
        .map_err(|e| e.to_string())
    }

    /// Pause between section restriction requests so a course open does not hammer Banner.
    pub const RESTRICTION_GAP: std::time::Duration = std::time::Duration::from_millis(300);

    fn post_section_form(&self, endpoint: &str, term: &str, crn: &str) -> Result<String, String> {
        let url = format!("{}searchResults/{endpoint}", self.ssb());
        let body = section_form_body(term, crn);
        perform(|| {
            classify(
                same_host_agent(&url)
                    .post(&url)
                    .set(
                        "Content-Type",
                        "application/x-www-form-urlencoded; charset=UTF-8",
                    )
                    .timeout(std::time::Duration::from_secs(25))
                    .send_string(&body),
            )
        })?
        .into_string()
        .map_err(|e| e.to_string())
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
    pub course_key: CourseKey,
    pub crn: String,
    pub section_number: String,
    pub class_type: String,
    pub seats_remaining: i32,
    /// A queue count alone does not establish how much room remains.
    pub waitlist_remaining: Option<i32>,
    /// `None` when the response had no waitlist fields.
    pub waitlist_count: Option<i32>,
    pub waitlist_capacity: i32,
    pub seat_capacity: i32,
}

pub fn parse_live_seats(json: &str, subject: &str, number: &str) -> Result<Vec<LiveSeat>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let key = CourseKey {
        subject: subject.into(),
        number: number.into(),
    };
    live_counts(course_sections(&value, &key)?)
}

fn live_counts(rows: Vec<BannerSection>) -> Result<Vec<LiveSeat>, String> {
    rows.into_iter()
        .map(|row| {
            let (waitlist_count, waitlist_remaining) = row.waitlist_counts()?;
            Ok(LiveSeat {
                course_key: CourseKey {
                    subject: row.subject,
                    number: row.course_number,
                },
                crn: row.course_reference_number,
                section_number: row.sequence_number.unwrap_or_default(),
                class_type: row.schedule_type_description.unwrap_or_default(),
                seats_remaining: row
                    .cross_list_available
                    .or(row.seats_available)
                    .ok_or("Banner omitted available seats")?,
                waitlist_remaining,
                waitlist_count,
                waitlist_capacity: row.wait_capacity.unwrap_or(0),
                seat_capacity: row
                    .cross_list_capacity
                    .or(row.maximum_enrollment)
                    .unwrap_or(0),
            })
        })
        .collect()
}

impl LiveSeat {
    pub fn open_seats(&self) -> i32 {
        open_seats(self.seats_remaining, self.waitlist_count.unwrap_or(0))
    }
}

impl From<&CourseSection> for LiveSeat {
    fn from(section: &CourseSection) -> Self {
        Self {
            course_key: section.course_key(),
            crn: section.crn.clone(),
            section_number: section.section_number.clone(),
            class_type: section.class_type.clone(),
            seats_remaining: section.seats_remaining,
            seat_capacity: section.seat_capacity,
            waitlist_count: Some(section.waitlist_count),
            waitlist_capacity: section.waitlist_capacity,
            waitlist_remaining: Some(section.waitlist_remaining),
        }
    }
}

/// Only borrow labels from matching snapshot rows. Counts, including unknown
/// waitlist availability, must come from the current response.
pub fn sections_with_live_seats(
    snapshot: &[CourseSection],
    watched: &[(String, CourseKey)],
    seats: Vec<LiveSeat>,
) -> Vec<LiveSeat> {
    let watched: HashSet<_> = watched.iter().map(|(crn, key)| (key, crn)).collect();
    seats
        .into_iter()
        .filter(|seat| watched.contains(&(&seat.course_key, &seat.crn)))
        .map(|mut seat| {
            if let Some(section) = snapshot
                .iter()
                .find(|s| s.crn == seat.crn && s.course_key() == seat.course_key)
            {
                if seat.section_number.is_empty() {
                    seat.section_number.clone_from(&section.section_number);
                }
                if seat.class_type.is_empty() {
                    seat.class_type.clone_from(&section.class_type);
                }
            }
            seat
        })
        .collect()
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
        course_sections, faculty_instructors, faculty_url, parse_live_seats, search_url,
        section_form_body, session_form_body, term_list_url, BannerClient, LiveSeat,
    };
    use crate::{catalog, model::*, watchlist};
    use std::collections::HashMap;

    struct FixtureRequest {
        line: String,
        headers: String,
        body: String,
    }

    fn tcp_fixture(
        responses: impl IntoIterator<Item = (&'static str, &'static str, &'static str)> + Send + 'static,
    ) -> (BannerClient, std::thread::JoinHandle<Vec<FixtureRequest>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = BannerClient {
            base: format!("http://{}", listener.local_addr().unwrap()),
        };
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

    #[test]
    fn redirects_stay_on_the_requested_host() {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        // A missing trailing slash on the catalog site is answered this way.
        let (client, server) = tcp_fixture([
            ("301 Moved Permanently", "Location: /page/\r\n", ""),
            ("200 OK", "", "page"),
        ]);
        assert_eq!(client.get("/page").unwrap(), "page");
        let lines: Vec<_> = server.join().unwrap().into_iter().map(|r| r.line).collect();
        assert_eq!(lines, ["GET /page HTTP/1.1", "GET /page/ HTTP/1.1"]);

        // The same machine under another name stands in for another site.
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        other.set_nonblocking(true).unwrap();
        let location: &'static str = format!(
            "Location: http://localhost:{}/page\r\n",
            other.local_addr().unwrap().port()
        )
        .leak();
        let contacts = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicUsize::new(0));
        let watcher = {
            let (contacts, stop) = (contacts.clone(), stop.clone());
            std::thread::spawn(move || {
                while stop.load(Ordering::SeqCst) == 0 {
                    if other.accept().is_ok() {
                        contacts.fetch_add(1, Ordering::SeqCst);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                // Count a connection still waiting when the requests ended.
                while other.accept().is_ok() {
                    contacts.fetch_add(1, Ordering::SeqCst);
                }
            })
        };
        // One response per request: a refused redirect is not retried.
        let (client, server) =
            tcp_fixture([("302 Found", location, ""), ("302 Found", location, "")]);
        let get = client.get("/page");
        let post = client.open_session("202710");
        stop.store(1, Ordering::SeqCst);
        watcher.join().unwrap();
        assert_eq!(contacts.load(Ordering::SeqCst), 0);
        assert_eq!(get.unwrap_err(), "a redirect to another site was refused");
        assert_eq!(post.unwrap_err(), "a redirect to another site was refused");
        assert_eq!(server.join().unwrap().len(), 2);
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
    fn watch_seeded_from_refreshed_queue_alerts_on_the_first_clear_check() {
        let session = ("200 OK", "Set-Cookie: JSESSIONID=fixture\r\n", "{}");
        let queued = (
            "200 OK",
            "",
            r#"{"success":true,"data":[
            {"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000",
             "seatsAvailable":2,"waitCapacity":10,"waitAvailable":7}]}"#,
        );
        let clear = (
            "200 OK",
            "",
            r#"{"success":true,"data":[
            {"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000",
             "seatsAvailable":2,"waitCapacity":10,"waitAvailable":10}]}"#,
        );
        let (client, server) = tcp_fixture([
            session,
            queued,
            ("200 OK", "", r#"{"fmt":[]}"#),
            ("404 Not Found", "", ""),
            session,
            clear,
        ]);
        let mut catalog: TermCatalog = serde_json::from_value(serde_json::json!({
            "version":1,"term":{"code":"202710","bannerDescription":"Fall"},
            "courses":[{"subject":"CS","number":"3000","title":"Example"}],
            "sections":[],"subjects":[],"attributes":[],"campuses":[]
        }))
        .unwrap();
        let key = CourseKey::parse("CS 3000").unwrap();
        assert!(client.refresh_course(&mut catalog, &key, 1.).unwrap());
        let section = &catalog.sections[0];
        assert_eq!((section.seats_remaining, section.waitlist_count), (2, 3));
        let items = [WatchItem {
            term_code: catalog.term.code.clone(),
            ..WatchItem::seed(section)
        }];
        assert_eq!(items[0].last_seats_remaining, 0);
        assert_eq!(items[0].last_waitlist_remaining, 7);
        let result = watchlist::fetch(
            &items,
            &catalog.term.code,
            &catalog.sections,
            |term, keys| client.live_seats_for_keys(term, keys),
        );
        server.join().unwrap();
        let outcome = result.compare(&items, 2.);
        assert_eq!(outcome.alerts.len(), 1);
        assert_eq!(outcome.alerts[0].kind, watchlist::AlertKind::Seats);
        assert_eq!(outcome.alerts[0].seats_remaining, 2);
        assert!(result.compare(&outcome.items, 3.).alerts.is_empty());
    }

    #[test]
    fn ambiguous_queue_cannot_seed_an_open_watch() {
        let key = CourseKey::parse("CS 3000").unwrap();
        for fields in [
            r#""waitAvailable":7"#,
            r#""waitCapacity":10"#,
            r#""waitCapacity":10,"waitCount":0,"waitAvailable":7"#,
        ] {
            let body = format!(
                r#"{{"data":[{{"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000","seatsAvailable":2,{fields}}}]}}"#
            );
            let rows = course_sections(&serde_json::from_str(&body).unwrap(), &key).unwrap();
            let sections = catalog::make_sections(&rows, &HashMap::new());
            assert!(!sections[0].is_open());
            assert_eq!(WatchItem::seed(&sections[0]).last_seats_remaining, 0);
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
        let rows = course_sections(&page, &key).unwrap();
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
        assert!(course_sections(&serde_json::json!({"success": false, "data": []}), &key).is_err());
        assert!(
            course_sections(&serde_json::json!({"success": true, "data": null}), &key)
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

    fn present_watch() -> WatchItem {
        WatchItem {
            term_code: "202710".into(),
            last_checked_at: Some(1.),
            last_notified_at: Some(0.5),
            ..WatchItem::seed(&section_shell("1", 0, 40))
        }
    }

    fn check_response(
        watch: &WatchItem,
        response: Result<Vec<LiveSeat>, String>,
    ) -> watchlist::Outcome {
        let items = std::slice::from_ref(watch);
        let result = watchlist::fetch(items, "", &[], |_, _| response.clone());
        result.compare(items, 2.)
    }

    fn assert_check_failed(response: Result<Vec<LiveSeat>, String>) {
        let watch = present_watch();
        let report = check_response(&watch, response);
        assert!(report.checked_term_codes.is_empty());
        assert!(report.missing_ids.is_empty());
        assert!(report.alerts.is_empty());
        assert_eq!(report.items, [watch]);
    }

    #[test]
    fn failed_or_incomplete_search_is_not_a_missing_watch() {
        for body in [
            r#"{"success":false,"data":[]}"#,
            r#"{"success":"true","data":[]}"#,
            r#"{"success":null,"data":[]}"#,
            r#"{"success":1,"data":[]}"#,
            r#"{"success":true,"data":{}}"#,
            r#"{"success":true,"totalCount":1,"data":null}"#,
            r#"{"success":true,"totalCount":"1","data":null}"#,
            r#"{"success":true,"totalCount":null,"data":[]}"#,
            r#"{"success":true,"totalCount":-1,"data":[]}"#,
            r#"{"success":true,"totalCount":0.5,"data":[]}"#,
            r#"{"success":true,"totalCount":0,"data":[
                {"courseReferenceNumber":"2","subject":"CS","courseNumber":"3000","seatsAvailable":2}]}"#,
            r#"{"success":true,"totalCount":2,"data":[
                {"courseReferenceNumber":"2","subject":"CS","courseNumber":"3000","seatsAvailable":2},
                {"courseReferenceNumber":"2","subject":"CS","courseNumber":"3000","seatsAvailable":2}]}"#,
            r#"{"success":true,"data":[{}]}"#,
            r#"{"data":[{"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000"}]}"#,
        ] {
            assert_check_failed(parse_live_seats(body, "CS", "3000"));
        }
        let watch = present_watch();
        for data in ["null", "[]"] {
            let body = format!(r#"{{"success":true,"totalCount":0,"data":{data}}}"#);
            let report = check_response(&watch, parse_live_seats(&body, "CS", "3000"));
            assert_eq!(report.missing_ids, [watch.id()]);
            assert_eq!(report.items[0].last_checked_at, Some(2.));
            assert_eq!(report.items[0].last_notified_at, watch.last_notified_at);
        }
    }

    #[test]
    fn live_search_requires_distinct_pages_and_keeps_the_initial_total() {
        let key = CourseKey::parse("CS 3000").unwrap();
        let session = ("200 OK", "Set-Cookie: JSESSIONID=fixture\r\n", "{}");
        let first = (
            "200 OK",
            "",
            r#"{"totalCount":3,"data":[
            {"courseReferenceNumber":"2","subject":"CS","courseNumber":"3000","seatsAvailable":0}]}"#,
        );
        let middle = (
            "200 OK",
            "",
            r#"{"data":[
            {"courseReferenceNumber":"3","subject":"CS","courseNumber":"3000","seatsAvailable":0}]}"#,
        );
        let last = (
            "200 OK",
            "",
            r#"{"data":[
            {"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000","seatsAvailable":2}]}"#,
        );
        for second in [
            first,
            (
                "200 OK",
                "",
                r#"{"totalCount":2,"data":[
                {"courseReferenceNumber":"3","subject":"CS","courseNumber":"3000","seatsAvailable":0}]}"#,
            ),
            ("200 OK", "", r#"{"success":true,"data":null}"#),
            (
                "200 OK",
                "",
                r#"{"success":true,"totalCount":"1","data":null}"#,
            ),
        ] {
            let (client, server) = tcp_fixture([session, first, second]);
            assert_check_failed(
                client
                    .fetch_course_pages("202710", &key, 1)
                    .and_then(super::live_counts),
            );
            server.join().unwrap();
        }
        let (client, server) = tcp_fixture([session, first, middle, last]);
        let response = client
            .fetch_course_pages("202710", &key, 1)
            .and_then(super::live_counts);
        let report = check_response(&present_watch(), response);
        assert_eq!(report.alerts.len(), 1);
        assert_eq!(report.alerts[0].crn, "1");
        let requests = server.join().unwrap();
        assert!(requests[3].line.contains("pageOffset=2&"));
    }

    #[test]
    fn live_search_rejects_the_wrong_term_then_recovers_with_queue_counts() {
        let session = ("200 OK", "Set-Cookie: JSESSIONID=fixture\r\n", "{}");
        let page = (
            "200 OK",
            "",
            r#"{"success":true,"data":[{"term":"202710",
            "courseReferenceNumber":"1","subject":"CS","courseNumber":"3000",
            "crossListCapacity":50,"maximumEnrollment":20,"crossListAvailable":2.0,
            "seatsAvailable":0,"waitCapacity":10,"waitAvailable":8}]}"#,
        );
        let (client, server) = tcp_fixture([session, page, session, page]);
        assert!(client.live_seats("202730", "CS", "3000").is_err());
        let seats = client.live_seats("202710", "CS", "3000").unwrap();
        assert_eq!(
            (
                seats[0].seats_remaining,
                seats[0].seat_capacity,
                seats[0].waitlist_count
            ),
            (2, 50, Some(2))
        );
        server.join().unwrap();
    }

    #[test]
    fn crn_reassigned_to_another_course_does_not_open_the_original_watch() {
        let session = ("200 OK", "Set-Cookie: JSESSIONID=fixture\r\n", "{}");
        let empty = ("200 OK", "", r#"{"success":true,"data":[]}"#);
        let other = (
            "200 OK",
            "",
            r#"{"success":true,"data":[
            {"courseReferenceNumber":"1","subject":"CS","courseNumber":"3500","seatsAvailable":9},
            {"courseReferenceNumber":"2","subject":"CS","courseNumber":"3500","seatsAvailable":2}
        ]}"#,
        );
        let (client, server) = tcp_fixture([session, empty, session, other]);
        let first = present_watch();
        let second = WatchItem {
            crn: "2".into(),
            course_key: CourseKey::parse("CS 3500").unwrap(),
            ..first.clone()
        };
        let items = [first, second];
        // Both cached rows still describe CS 3000.
        let snapshot = [section_shell("1", 0, 40), section_shell("2", 0, 40)];
        let result = watchlist::fetch(&items, "202710", &snapshot, |term, keys| {
            client.live_seats_for_keys(term, keys)
        });
        server.join().unwrap();
        assert!(result.errors.is_empty());
        let outcome = result.compare(&items, 2.);
        assert_eq!(outcome.missing_ids, [items[0].id()]);
        assert_eq!(outcome.items[0].last_seats_remaining, 0);
        assert_eq!(outcome.items[1].last_seats_remaining, 2);
        assert_eq!(outcome.alerts.len(), 1);
        assert_eq!(outcome.alerts[0].course_key, items[1].course_key);
        assert_eq!(outcome.alerts[0].crn, "2");
        assert_eq!(outcome.alerts[0].section_name, "Section 01");
    }

    #[test]
    fn live_seat_json_keeps_exact_course() {
        let json = r#"{"success":true,"totalCount":2,"data":[
            {"courseReferenceNumber":"12345","subject":"CS","courseNumber":"3000","seatsAvailable":3,"waitCapacity":1,"waitAvailable":1,"maximumEnrollment":40},
            {"courseReferenceNumber":"99999","subject":"CS","courseNumber":"3001","seatsAvailable":8,"waitAvailable":0,"maximumEnrollment":30}
        ]}"#;
        let seats = parse_live_seats(json, "CS", "3000").unwrap();
        assert_eq!(seats.len(), 1);
        assert_eq!(seats[0].crn, "12345");
        assert_eq!(seats[0].seats_remaining, 3);
        assert_eq!(seats[0].waitlist_remaining, Some(1));
        assert_eq!(seats[0].seat_capacity, 40);
    }

    #[test]
    fn invalid_queue_data_preserves_the_check_until_one_verified_opening() {
        let seats = |fields: &str| {
            let body = format!(
                r#"{{"success":true,"data":[{{
                "courseReferenceNumber":"1","subject":"CS","courseNumber":"3000",
                "seatsAvailable":2,{fields}
            }}]}}"#
            );
            parse_live_seats(&body, "CS", "3000")
        };
        for fields in [
            r#""waitCapacity":10,"waitAvailable":7,"waitCount":0"#,
            r#""waitCapacity":10,"waitAvailable":10,"waitCount":2"#,
            r#""waitCount":-1"#,
            r#""waitCount":-0.1"#,
            r#""waitCapacity":-1,"waitCount":0"#,
            r#""waitCapacity":10,"waitAvailable":-1"#,
            r#""waitCapacity":10,"waitCount":11"#,
            r#""waitCapacity":10,"waitAvailable":11"#,
            r#""waitCapacity":10"#,
            r#""waitAvailable":7"#,
            r#""waitAvailable":0"#,
        ] {
            assert_check_failed(seats(fields));
        }
        let mut watch = present_watch();
        for fields in [
            r#""waitCount":3"#,
            r#""waitCapacity":10,"waitAvailable":7"#,
            r#""waitCapacity":10,"waitCount":3"#,
        ] {
            let report = check_response(&watch, seats(fields));
            assert_eq!(report.checked_term_codes, ["202710"]);
            assert!(report.alerts.is_empty());
            watch = report.items[0].clone();
            assert_eq!(watch.last_seats_remaining, 0);
        }
        let open = r#""waitCapacity":10,"waitAvailable":10,"waitCount":0"#;
        let report = check_response(&watch, seats(open));
        assert_eq!(report.alerts.len(), 1);
        assert_eq!(report.alerts[0].kind, watchlist::AlertKind::Seats);
        assert!(check_response(&report.items[0], seats(open))
            .alerts
            .is_empty());
    }

    #[test]
    fn count_only_check_holds_seats_without_resetting_waitlist_room() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut watch = present_watch();
        watch.notify_on_waitlist = true;
        watch.last_waitlist_remaining = 7;
        let complete = r#""waitCapacity":10,"waitCount":3,"waitAvailable":7"#;
        for (time, fields, room) in [
            (2., complete, Some(7)),
            (3., r#""waitCount":10"#, None),
            (4., complete, Some(7)),
        ] {
            let body = format!(
                r#"{{"data":[{{"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000","seatsAvailable":2,{fields}}}]}}"#
            );
            let items = std::slice::from_ref(&watch);
            let result =
                watchlist::fetch(items, "", &[], |_, _| parse_live_seats(&body, "CS", "3000"));
            assert_eq!(result.live["202710"][0].waitlist_remaining, room);
            let outcome = result.compare(items, time);
            assert!(outcome.alerts.is_empty());
            watch = outcome.items.into_iter().next().unwrap();
            assert_eq!(watch.last_checked_at, Some(time));
            assert_eq!(watch.last_notified_at, Some(0.5));
            assert_eq!(watch.last_seats_remaining, 0);
            assert_eq!(watch.last_waitlist_remaining, 7);
            let expected = if room.is_some() {
                "Full · 7 waitlist spots open · just now"
            } else {
                "Full · just now"
            };
            assert_eq!(watchlist::row_line(&watch, time), expected);
            let saved = UserData {
                watchlist: vec![watch],
                ..UserData::default()
            };
            crate::store::save_user(&dir, &saved).unwrap();
            watch = crate::store::load_user_checked(&dir)
                .unwrap()
                .watchlist
                .remove(0);
            assert_eq!(watchlist::row_line(&watch, time), expected);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn losing_every_waitlist_field_is_not_a_cleared_queue() {
        let seats = |fields: &str| {
            let body = format!(
                r#"{{"data":[{{"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000","seatsAvailable":2{fields}}}]}}"#
            );
            parse_live_seats(&body, "CS", "3000")
        };
        let check = |watch: &WatchItem, fields: &str, time: f64| {
            let items = std::slice::from_ref(watch);
            let result = watchlist::fetch(items, "", &[], |_, _| seats(fields));
            (result.errors.clone(), result.compare(items, time))
        };
        let complete = r#","waitCapacity":10,"waitCount":3,"waitAvailable":7"#;
        let mut opted_in = present_watch();
        opted_in.notify_on_waitlist = true;
        opted_in.last_waitlist_remaining = 7;
        // Saved by a version that did not record the queue.
        opted_in.last_waitlist_count = None;
        let (errors, outcome) = check(&opted_in, "", 2.);
        assert_eq!(errors.len(), 1);
        assert_eq!(outcome.items, std::slice::from_ref(&opted_in));

        let (errors, outcome) = check(&opted_in, complete, 2.);
        assert!(errors.is_empty() && outcome.alerts.is_empty());
        let queued = outcome.items[0].clone();
        assert_eq!(queued.last_waitlist_count, Some(3));
        let (errors, outcome) = check(&queued, "", 3.);
        assert_eq!(errors, ["202710 (Banner omitted the waitlist for CRN 1)"]);
        assert!(outcome.alerts.is_empty() && outcome.missing_ids.is_empty());
        assert_eq!(outcome.items, std::slice::from_ref(&queued));
        let (_, outcome) = check(&queued, complete, 4.);
        assert!(outcome.alerts.is_empty());

        // An explicit zero does clear the queue.
        for fields in [
            r#","waitCapacity":0"#,
            r#","waitCount":0"#,
            r#","waitCapacity":10,"waitCount":0,"waitAvailable":10"#,
        ] {
            let (errors, outcome) = check(&queued, fields, 4.);
            assert!(errors.is_empty());
            assert_eq!(outcome.alerts.len(), 1);
            assert_eq!(outcome.alerts[0].kind, watchlist::AlertKind::Seats);
            // Without a queue, absent waitlist fields do not block a check.
            let (errors, outcome) = check(&outcome.items[0], "", 5.);
            assert!(errors.is_empty() && outcome.alerts.is_empty());
            assert_eq!(outcome.items[0].last_checked_at, Some(5.));
        }
        let (errors, outcome) = check(&present_watch(), "", 2.);
        assert!(errors.is_empty());
        assert_eq!(outcome.alerts.len(), 1);
    }

    #[test]
    fn incomplete_then_absent_counts_keep_a_queue_until_explicit_clearance() {
        let key = CourseKey::parse("CS 3000").unwrap();
        for incomplete in [
            r#","waitCapacity":10"#,
            r#","waitCapacity":10,"waitCount":0,"waitAvailable":7"#,
        ] {
            let mut catalog: TermCatalog = serde_json::from_value(serde_json::json!({
                "version":1,"term":{"code":"202710","bannerDescription":"Fall"},
                "courses":[{"subject":"CS","number":"3000","title":"Example"}],
                "sections":[],"subjects":[],"attributes":[],"campuses":[]
            }))
            .unwrap();
            let body = |fields: &str| {
                format!(
                    r#"{{"data":[{{"courseReferenceNumber":"1","subject":"CS","courseNumber":"3000","seatsAvailable":2{fields}}}]}}"#
                )
            };
            let refresh = |catalog: &mut TermCatalog, fields: &str, time| {
                let rows =
                    course_sections(&serde_json::from_str(&body(fields)).unwrap(), &key).unwrap();
                assert!(catalog::apply_course_refresh(catalog, &key, &rows, time));
            };
            refresh(
                &mut catalog,
                r#","waitCapacity":10,"waitCount":3,"waitAvailable":7"#,
                1.,
            );
            refresh(&mut catalog, incomplete, 2.);
            let items = [WatchItem {
                term_code: catalog.term.code.clone(),
                ..WatchItem::seed(&catalog.sections[0])
            }];
            refresh(&mut catalog, "", 3.);
            let section = &catalog.sections[0];
            assert_eq!(
                (
                    section.seats_remaining,
                    section.waitlist_capacity,
                    section.waitlist_count,
                    section.waitlist_remaining
                ),
                (2, 10, 3, 7)
            );
            assert!(!section.is_open());
            let check = |fields: &str| {
                watchlist::fetch(&items, "202710", &catalog.sections, |_, _| {
                    parse_live_seats(&body(fields), "CS", "3000")
                })
            };
            let absent = check("");
            assert_eq!(absent.errors.len(), 1);
            let unchanged = absent.compare(&items, 4.);
            assert!(unchanged.alerts.is_empty());
            assert_eq!(unchanged.items, items);
            let clear = r#","waitCount":0"#;
            let cleared = check(clear).compare(&items, 5.);
            assert_eq!(cleared.alerts.len(), 1);
            assert_eq!(cleared.alerts[0].kind, watchlist::AlertKind::Seats);
            assert!(check(clear).compare(&cleared.items, 6.).alerts.is_empty());
            refresh(&mut catalog, clear, 7.);
            assert_eq!(catalog.sections[0].open_seats(), 2);
        }
    }

    #[test]
    fn refresh_without_waitlist_fields_keeps_a_known_queue() {
        let key = CourseKey::parse("CS 3000").unwrap();
        let rows = course_sections(
            &serde_json::json!({"data":[{"courseReferenceNumber":"1","subject":"CS",
                "courseNumber":"3000","seatsAvailable":2}]}),
            &key,
        )
        .unwrap();
        let mut queued = section_shell("1", 2, 40);
        queued.waitlist_capacity = 10;
        queued.waitlist_count = 3;
        queued.waitlist_remaining = 7;
        let refresh = |prior: CourseSection| {
            catalog::make_sections(&rows, &HashMap::from([("1".to_string(), prior)])).remove(0)
        };
        let mut kept = refresh(queued.clone());
        for _ in 0..2 {
            assert_eq!((kept.waitlist_count, kept.waitlist_remaining), (3, 7));
            assert!(!kept.is_open());
            kept = refresh(kept);
        }
        // The CRN used to belong to another course.
        queued.number = "3500".into();
        assert!(refresh(queued).is_open());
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
            (Some(7), 10)
        );
        assert_eq!(
            (seats[1].waitlist_count, seats[1].waitlist_capacity),
            (None, 0)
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
        for path in [
            "undergraduate/foo/",
            "/undergraduate/foo/",
            "https://catalog.northeastern.edu/undergraduate/foo/",
            "http://Catalog.Northeastern.edu/undergraduate/foo/",
        ] {
            assert_eq!(
                super::requirements_url(path).unwrap(),
                "https://catalog.northeastern.edu/undergraduate/foo/"
            );
        }
        for path in [
            "https://example.edu/x",
            "https://catalog.northeastern.edu.example.edu/x",
            "https://catalog.northeastern.edu@example.edu/x",
        ] {
            assert!(super::requirements_url(path).is_err(), "{path}");
        }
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
            seats_remaining: 4,
            waitlist_remaining: Some(7),
            waitlist_count: Some(3),
            waitlist_capacity: 10,
            seat_capacity: 42,
            ..LiveSeat::from(&snapshot[0])
        }];
        let updated = super::sections_with_live_seats(&snapshot, &watched, seats);
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].crn, "12726");
        assert_eq!(updated[0].seats_remaining, 4);
        assert_eq!(updated[0].waitlist_remaining, Some(7));
        assert_eq!(updated[0].seat_capacity, 42);
        assert_eq!(updated[0].waitlist_count, Some(3));
        assert_eq!(updated[0].waitlist_capacity, 10);
        assert_eq!(updated[0].open_seats(), 0);
        assert_eq!(updated[0].course_key.subject, "CS");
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
