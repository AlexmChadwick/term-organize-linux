//! Term Organize for Linux. Unofficial, and not affiliated with Northeastern University or Sandbox.

mod search_provider;
mod ui;

use std::collections::HashMap;
use std::path::PathBuf;
use termorganize_core::archive;
use termorganize_core::banner::{self, BannerClient};
use termorganize_core::index::CatalogIndex;
use termorganize_core::links::{self, AppLink};
use termorganize_core::model::*;
use termorganize_core::search::{self, SearchQuery};
use termorganize_core::store;
use termorganize_core::watchlist;

fn application_id() -> &'static str {
    if std::env::var("FLATPAK_ID").as_deref() == Ok(store::FLATPAK_APP_ID) {
        store::FLATPAK_APP_ID
    } else {
        store::NATIVE_APP_ID
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Term Organize: unofficial Northeastern term planner\n\n  termorganize [file-or-link]\n  termorganize --search QUERY\n  termorganize --search-provider\n  termorganize --seat-watch\n  termorganize --smoke\n  termorganize --version");
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("Term Organize {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--seat-watch") {
        std::process::exit(seat_watch());
    }
    if args.iter().any(|a| a == "--search-provider") {
        std::process::exit(search_provider::serve());
    }
    if let Some(query) = args
        .iter()
        .position(|a| a == "--search")
        .and_then(|i| args.get(i + 1))
    {
        print_search(query);
        return;
    }
    let smoke = args.iter().any(|a| a == "--smoke");
    let open = args.into_iter().find(|a| !a.starts_with('-'));
    ui::run(open, smoke);
}

pub fn load_index() -> Option<CatalogIndex> {
    let preferred = store::load().preferences.selected_term_code;
    if let Some(code) = preferred.as_deref() {
        if let Some(index) = crate::ui::index_for_code(code) {
            return Some(index);
        }
    }
    archive::bundled_term_codes()
        .iter()
        .find_map(|code| crate::ui::index_for_code(code))
}

fn print_search(text: &str) {
    let Some(index) = load_index() else {
        eprintln!("No catalog snapshot found. Set TERMORGANIZE_DATA or run from the repo.");
        std::process::exit(1);
    };
    let response = search::search(
        &SearchQuery {
            text: text.into(),
            ..SearchQuery::default()
        },
        &index,
    );
    if let Some(section) = &response.crn_match {
        println!("crn\t{}\t{}", section.crn, section.course_key());
    }
    for hit in response.results.iter().take(8) {
        println!(
            "{}\t{}\t{}",
            hit.course.code(),
            hit.course.title,
            hit.course.credits_label()
        );
    }
}

fn seat_watch() -> i32 {
    let Some(index) = load_index() else {
        eprintln!("termorganize: no catalog for seat watch");
        return 1;
    };
    let mut failed = false;
    let mut watched = 0;
    let mut alerts = None;
    let saved = store::run_seat_check(&store::data_dir(), &index, |items| {
        watched = items.len();
        let live = live_sections(items, &index, &mut failed);
        if live.is_empty() && !items.is_empty() {
            return None;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let report = watchlist::compare(items, &live, now);
        alerts = Some(report.alerts);
        Some(report.items)
    });
    if let Err(error) = saved {
        eprintln!("termorganize: could not save seat results ({error})");
        failed = true;
    }
    let Some(alerts) = alerts else {
        return 1;
    };
    for alert in &alerts {
        let _ = std::process::Command::new("notify-send")
            .args(["--app-name=Term Organize", &alert.title(), &alert.body()])
            .status();
        println!("alert\t{}\t{}", alert.crn, alert.body());
    }
    if alerts.is_empty() {
        println!("ok\t{watched} watched");
    }
    if failed {
        1
    } else {
        0
    }
}

/// Current Banner seats for the watched sections, by term. A term that could not
/// be refreshed is left out and sets `failed`.
fn live_sections(
    watched: &[WatchItem],
    index: &CatalogIndex,
    failed: &mut bool,
) -> HashMap<String, Vec<CourseSection>> {
    let client = BannerClient::default();
    let mut live: HashMap<String, Vec<CourseSection>> = HashMap::new();
    let mut terms: Vec<String> = watched.iter().map(|item| item.term_code.clone()).collect();
    terms.sort();
    terms.dedup();
    for term_code in &terms {
        let items: Vec<_> = watched
            .iter()
            .filter(|item| &item.term_code == term_code)
            .cloned()
            .collect();
        let mut keys: Vec<(String, String)> = items
            .iter()
            .map(|item| {
                (
                    item.course_key.subject.clone(),
                    item.course_key.number.clone(),
                )
            })
            .collect();
        keys.sort();
        keys.dedup();
        let pairs: Vec<(String, CourseKey)> = items
            .iter()
            .map(|item| (item.crn.clone(), item.course_key.clone()))
            .collect();
        match client.live_seats_for_keys(term_code, &keys) {
            Ok(seats) => {
                let snapshot = if term_code == &index.catalog.term.code {
                    index.catalog.sections.as_slice()
                } else {
                    &[]
                };
                live.insert(
                    term_code.clone(),
                    banner::sections_with_live_seats(snapshot, &pairs, &seats),
                );
            }
            Err(error) => {
                eprintln!("termorganize: could not refresh seats for {term_code} ({error})");
                *failed = true;
            }
        }
    }
    live
}

pub fn open_target(raw: &str) -> Option<AppLink> {
    if raw.contains("://") {
        return links::parse(raw);
    }
    let path = PathBuf::from(raw);
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return Some(AppLink::File {
            path: path.display().to_string(),
        });
    }
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
    {
        return Some(AppLink::File {
            path: path.display().to_string(),
        });
    }
    None
}
