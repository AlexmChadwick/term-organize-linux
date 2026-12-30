//! Shared models. JSON field names match the Swift `Codable` catalogs and user data.

mod course;
mod degree;
mod preferences;
mod program;
mod requisite;
mod restriction;
mod section;
mod term;
mod user;

pub use course::*;
pub use degree::*;
pub use preferences::*;
pub use program::*;
pub use requisite::*;
pub use restriction::*;
pub use section::*;
pub use term::*;
pub use user::*;

use icu_collator::{preferences::CollationNumericOrdering, CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermCatalog {
    pub version: i32,
    pub term: Term,
    #[serde(default)]
    pub generated_at: f64,
    #[serde(default)]
    pub sections_updated_at: f64,
    pub courses: Vec<Course>,
    pub sections: Vec<CourseSection>,
    pub subjects: Vec<Subject>,
    pub attributes: Vec<AttributeInfo>,
    pub campuses: Vec<Campus>,
}

impl TermCatalog {
    pub fn recompute_postreqs(&mut self) {
        use std::collections::{BTreeSet, HashMap};
        let mut map: HashMap<CourseKey, BTreeSet<CourseKey>> = HashMap::new();
        for course in &self.courses {
            if let Some(prereqs) = &course.prereqs {
                for key in prereqs.referenced_courses() {
                    map.entry(key).or_default().insert(course.key());
                }
            }
        }
        for course in &mut self.courses {
            course.postreqs = map
                .get(&course.key())
                .into_iter()
                .flatten()
                .cloned()
                .collect();
        }
    }
}

/// Swift compares lowercased strings using canonical Unicode equivalence.
pub(crate) fn lowercase_nfc(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.is_ascii() {
        return lower;
    }
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc()
        .normalize(&lower)
        .into_owned()
}

/// Follow Linux locale precedence and convert names like en_US.UTF-8 to ICU locales.
fn collation_locale() -> Locale {
    ["LC_ALL", "LC_COLLATE", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| {
            let name = value.split(['.', '@']).next()?;
            name.replace('_', "-").parse().ok()
        })
        .unwrap_or(Locale::UNKNOWN)
}

/// Locale-aware display order with decimal digit runs compared as numbers.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    static COLLATOR: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
        let mut prefs = CollatorPreferences::from(collation_locale());
        prefs.numeric_ordering = Some(CollationNumericOrdering::True);
        CollatorBorrowed::try_new(prefs, Default::default())
            .expect("compiled ICU collation data includes the root locale")
    });
    COLLATOR.compare(a, b)
}

pub fn list_join(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        _ => {
            let mut s = items[..items.len() - 1].join(", ");
            s.push_str(", and ");
            s.push_str(&items[items.len() - 1]);
            s
        }
    }
}
