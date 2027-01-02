//! Term Organize for Linux. Unofficial, and not affiliated with Northeastern University or Sandbox.

mod search_provider;
mod ui;

use std::path::PathBuf;
use termorganize_core::archive;
use termorganize_core::banner::BannerClient;
use termorganize_core::index::CatalogIndex;
use termorganize_core::links::{self, AppLink};
use termorganize_core::search::{self, SearchQuery};
use termorganize_core::store;
use termorganize_core::watchlist;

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
    let preferred = store::load_readable(&store::data_dir())
        .0
        .preferences
        .selected_term_code;
    if let Some(code) = preferred.as_deref() {
        if let Some(index) = crate::ui::index_for_code(code) {
            return Some(index);
        }
    }
    let available = archive::bundled_term_codes();
    let code = archive::launch_term_code(None, &available)?;
    crate::ui::index_for_code(code)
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
    let dir = store::data_dir();
    let (mut data, mut stamp) = match store::load_stamped_checked(&dir) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("termorganize: could not load watchlist ({error})");
            return 1;
        }
    };
    if data.watchlist.is_empty() {
        println!("ok\t0 watched");
        return 0;
    }
    let client = BannerClient::default();
    let index = load_index();
    let (term, sections) = index
        .as_ref()
        .map(|i| (i.catalog.term.code.as_str(), i.catalog.sections.as_slice()))
        .unwrap_or_default();
    let watched = data.watchlist.clone();
    let result = watchlist::fetch(&watched, term, sections, |term, keys| {
        client.live_seats_for_keys(term, keys)
    });
    for error in &result.errors {
        eprintln!("termorganize: could not refresh seats for {error}");
    }
    if result.live.is_empty() {
        return 1;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let alerts = match result.commit(&dir, &watched, now, &mut data, &mut stamp) {
        Ok(Some(alerts)) => alerts,
        Ok(None) => return i32::from(!result.errors.is_empty()),
        Err(error) => {
            eprintln!("termorganize: could not save seat check to user.json ({error})");
            return 1;
        }
    };
    for alert in &alerts {
        let _ = std::process::Command::new("notify-send")
            .args([
                "--app-name=Term Organize",
                &alert.notification_title(),
                &alert.body(),
            ])
            .status();
        println!("{}", alert.timer_record());
    }
    if alerts.is_empty() && result.errors.is_empty() {
        println!("ok\t{} watched", data.watchlist.len());
    }
    i32::from(!result.errors.is_empty())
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
