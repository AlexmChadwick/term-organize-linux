//! NUpath matching: at most two limited areas per course, completed courses first.
//! Also the section-attribute cache (`CourseAttributeRepository`).

use crate::index::CatalogIndex;
use crate::model::{College, CourseKey, NuPath, Term};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct NuCourse {
    pub id: String,
    pub paths: HashSet<NuPath>,
    pub is_completed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct NuRequirement {
    pub path: NuPath,
    pub count: i32,
    pub limited: bool,
}

impl NuRequirement {
    pub const ALL: [NuRequirement; 13] = [
        NuRequirement {
            path: NuPath::Nd,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Ei,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Ic,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Fq,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Si,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Ad,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Dd,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Er,
            count: 1,
            limited: true,
        },
        NuRequirement {
            path: NuPath::Wf,
            count: 1,
            limited: false,
        },
        NuRequirement {
            path: NuPath::Wi,
            count: 2,
            limited: false,
        },
        NuRequirement {
            path: NuPath::Wd,
            count: 1,
            limited: false,
        },
        NuRequirement {
            path: NuPath::Ex,
            count: 1,
            limited: false,
        },
        NuRequirement {
            path: NuPath::Ce,
            count: 1,
            limited: false,
        },
    ];
    pub fn title(self) -> String {
        format!("{} ({})", self.path.name(), self.path.short())
    }
}

pub const AREAS_PER_COURSE: usize = 2;

pub fn satisfied_through_coop(note: &str) -> Option<NuPath> {
    if !crate::degree_audit::is_coop_note(note) {
        return None;
    }
    let lower = note.to_ascii_lowercase();
    if lower.contains("integrating knowledge and skills through experience")
        || lower.contains("integration experience")
        || lower.contains("integration of experience")
    {
        return Some(NuPath::Ex);
    }
    if lower.contains("demonstrating thought and action in a capstone")
        || lower.contains("capstone experience")
    {
        return Some(NuPath::Ce);
    }
    // Short codes are case-sensitive whole words in catalog notes.
    let words = regex::Regex::new(r"\w+").unwrap();
    NuPath::ALL.into_iter().find(|path| {
        words
            .find_iter(note)
            .any(|word| word.as_str() == path.short())
    })
}

#[derive(Clone, Debug, Default)]
pub struct Matching {
    pub assigned: HashMap<NuPath, Vec<String>>,
}

impl Matching {
    pub fn new(courses: &[NuCourse], coop: &HashMap<NuPath, Vec<NuCourse>>) -> Self {
        Self::with_requirements(courses, &NuRequirement::ALL, coop)
    }

    /// `requirements` may be a subset (the optimality check uses only the areas it drew).
    pub fn with_requirements(
        courses: &[NuCourse],
        requirements: &[NuRequirement],
        coop: &HashMap<NuPath, Vec<NuCourse>>,
    ) -> Self {
        let limited: Vec<NuPath> = requirements
            .iter()
            .filter(|r| r.limited)
            .map(|r| r.path)
            .collect();
        let mut assigned = match_limited(&limited, courses);
        for req in requirements.iter().filter(|r| !r.limited) {
            let mut candidates: Vec<&NuCourse> = courses
                .iter()
                .filter(|c| c.paths.contains(&req.path))
                .collect();
            if let Some(extra) = coop.get(&req.path) {
                candidates.extend(extra.iter());
            }
            let mut ordered: Vec<&NuCourse> = candidates
                .iter()
                .copied()
                .filter(|c| c.is_completed)
                .collect();
            ordered.extend(candidates.iter().copied().filter(|c| !c.is_completed));
            let mut seen = HashSet::new();
            let ids: Vec<String> = ordered
                .into_iter()
                .filter(|c| seen.insert(c.id.clone()))
                .take(req.count as usize)
                .map(|c| c.id.clone())
                .collect();
            assigned.insert(req.path, ids);
        }
        Self { assigned }
    }
    pub fn courses_for(&self, path: NuPath) -> Vec<String> {
        self.assigned.get(&path).cloned().unwrap_or_default()
    }
}

fn match_limited(areas: &[NuPath], courses: &[NuCourse]) -> HashMap<NuPath, Vec<String>> {
    let mut load: Vec<Vec<NuPath>> = vec![vec![]; courses.len()];
    let mut owner: HashMap<NuPath, usize> = HashMap::new();
    fn augment(
        area: NuPath,
        courses: &[NuCourse],
        load: &mut [Vec<NuPath>],
        owner: &mut HashMap<NuPath, usize>,
        allowed: &dyn Fn(usize) -> bool,
        visited: &mut HashSet<usize>,
    ) -> bool {
        for index in 0..courses.len() {
            if !allowed(index) || !courses[index].paths.contains(&area) || !visited.insert(index) {
                continue;
            }
            if load[index].len() < AREAS_PER_COURSE {
                load[index].push(area);
                owner.insert(area, index);
                return true;
            }
            let others = load[index].clone();
            for other in others {
                if augment(other, courses, load, owner, allowed, visited) {
                    load[index].retain(|p| *p != other);
                    load[index].push(area);
                    owner.insert(area, index);
                    return true;
                }
            }
        }
        false
    }
    for completed_only in [true, false] {
        for area in areas {
            if owner.contains_key(area) {
                continue;
            }
            let mut visited = HashSet::new();
            let allowed = |index: usize| {
                if completed_only {
                    courses[index].is_completed
                } else {
                    true
                }
            };
            let _ = augment(
                *area,
                courses,
                &mut load,
                &mut owner,
                &allowed,
                &mut visited,
            );
        }
    }
    owner
        .into_iter()
        .map(|(path, index)| (path, vec![courses[index].id.clone()]))
        .collect()
}

/// Banner (or a test double) answering section attributes for a term.
pub trait AttributeSource {
    fn terms(&self) -> Result<Vec<Term>, String>;
    fn section_attributes(
        &self,
        term: &str,
        courses: &[CourseKey],
    ) -> Result<HashMap<CourseKey, HashSet<String>>, String>;
}

impl<T: AttributeSource + ?Sized> AttributeSource for std::sync::Arc<T> {
    fn terms(&self) -> Result<Vec<Term>, String> {
        (**self).terms()
    }

    fn section_attributes(
        &self,
        term: &str,
        courses: &[CourseKey],
    ) -> Result<HashMap<CourseKey, HashSet<String>>, String> {
        (**self).section_attributes(term, courses)
    }
}

/// Attributes of a course's sections, or why they weren't found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttributeLookup {
    Found {
        codes: HashSet<String>,
        term: String,
    },
    NotFound,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttributeEntry {
    codes: Option<Vec<String>>,
    term: Option<String>,
    checked_at: f64,
}

#[derive(Serialize, Deserialize)]
struct AttributeFile {
    version: i32,
    entries: BTreeMap<String, AttributeEntry>,
}

/// Finds NUpath and other attributes from loaded catalogs, then recent Banner terms.
/// Found answers last a month; courses with no sections last a week. Failures are not cached.
pub struct AttributeRepository<F> {
    pub fetcher: F,
    file: PathBuf,
    now: f64,
    window_months: i32,
    found_lifetime: f64,
    not_found_lifetime: f64,
    entries: HashMap<String, AttributeEntry>,
    loaded: bool,
    dirty: bool,
}

impl<F: AttributeSource> AttributeRepository<F> {
    pub const VERSION: i32 = 1;
    const BATCH: usize = 10;

    pub fn new(fetcher: F, directory: impl AsRef<Path>) -> Self {
        Self {
            fetcher,
            file: directory.as_ref().join("course-attributes.json"),
            now: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0),
            window_months: 36,
            found_lifetime: 30.0 * 24.0 * 3600.0,
            not_found_lifetime: 7.0 * 24.0 * 3600.0,
            entries: HashMap::new(),
            loaded: false,
            dirty: false,
        }
    }

    /// Drop the in-memory cache so the next call reads what another worker saved.
    pub fn reload(&mut self) {
        self.entries.clear();
        self.loaded = false;
        self.dirty = false;
    }

    /// An explicit retry can bypass the week-long negative cache for these keys
    /// without discarding any confirmed attributes or other courses' results.
    pub fn forget_missing(&mut self, keys: &[CourseKey]) {
        self.load();
        for key in keys {
            let name = key.to_string();
            if self
                .entries
                .get(&name)
                .is_some_and(|entry| entry.codes.is_none())
            {
                self.entries.remove(&name);
                self.dirty = true;
            }
        }
        self.save();
    }

    /// Answers available before starting any network requests.
    pub fn local_answers(
        &mut self,
        keys: &[CourseKey],
        indexes: &[CatalogIndex],
    ) -> HashMap<CourseKey, AttributeLookup> {
        self.load();
        keys.iter()
            .filter_map(|key| {
                let answer = from_loaded(key, indexes).or_else(|| self.cached(key))?;
                Some((key.clone(), answer))
            })
            .collect()
    }

    pub fn lookup(
        &mut self,
        keys: &[CourseKey],
        indexes: &[CatalogIndex],
    ) -> HashMap<CourseKey, AttributeLookup> {
        let mut results = self.local_answers(keys, indexes);
        let remaining: Vec<_> = keys
            .iter()
            .filter(|key| !results.contains_key(key))
            .cloned()
            .collect();
        let loaded: Vec<_> = indexes
            .iter()
            .map(|index| index.catalog.term.clone())
            .collect();
        results.extend(self.lookup_unlisted(&remaining, &loaded));
        results
    }

    /// Answers for courses that no loaded schedule lists, from the cache and then
    /// Banner. `loaded` names the schedules already checked, so Banner skips them.
    pub fn lookup_unlisted(
        &mut self,
        keys: &[CourseKey],
        loaded: &[Term],
    ) -> HashMap<CourseKey, AttributeLookup> {
        let mut results = self.local_answers(keys, &[]);
        let mut seen = HashSet::new();
        let mut remaining = Vec::new();
        for key in keys {
            if !results.contains_key(key) && seen.insert(key.clone()) {
                remaining.push(key.clone());
            }
        }
        if remaining.is_empty() {
            return results;
        }
        let mut terms = self.fetcher.terms().unwrap_or_default();
        terms.retain(|term| {
            // Banner uses YYYY, season (1 through 6), then college (0 for
            // semester). Term::college defaults to Neu even for unknown codes.
            let code = term.code.as_bytes();
            code.len() == 6
                && code[..4].iter().all(u8::is_ascii_digit)
                && !code.starts_with(b"0000")
                && matches!(code[4], b'1'..=b'6')
                && code[5] == b'0'
        });
        // An empty or unusable Banner response cannot establish a negative result.
        // Check before adding local terms, which the search below skips.
        if terms.is_empty() {
            for key in remaining {
                results.insert(key, AttributeLookup::Failed);
            }
            return results;
        }
        for term in loaded {
            if term.college() == College::Neu && !terms.iter().any(|have| have.code == term.code) {
                terms.push(term.clone());
            }
        }
        let window = attribute_window(&terms, self.window_months);
        let loaded: HashSet<String> = loaded.iter().map(|term| term.code.clone()).collect();
        for term in window.iter().filter(|term| !loaded.contains(&term.code)) {
            let mut start = 0;
            while start < remaining.len() {
                let end = (start + Self::BATCH).min(remaining.len());
                let batch = remaining[start..end].to_vec();
                start = end;
                match self.fetcher.section_attributes(&term.code, &batch) {
                    Ok(found) => {
                        for (key, codes) in found {
                            results.insert(
                                key.clone(),
                                AttributeLookup::Found {
                                    codes: codes.clone(),
                                    term: term.code.clone(),
                                },
                            );
                            self.store_found(&key, &codes, &term.code);
                        }
                    }
                    Err(_) => {
                        for key in &remaining {
                            results
                                .entry(key.clone())
                                .or_insert(AttributeLookup::Failed);
                        }
                        self.save();
                        return results;
                    }
                }
            }
            remaining.retain(|key| !results.contains_key(key));
            if remaining.is_empty() {
                break;
            }
        }
        for key in &remaining {
            if !results.contains_key(key) {
                results.insert(key.clone(), AttributeLookup::NotFound);
                self.store_missing(key);
            }
        }
        self.save();
        results
    }

    fn cached(&self, key: &CourseKey) -> Option<AttributeLookup> {
        let entry = self.entries.get(&key.to_string())?;
        let age = self.now - entry.checked_at;
        match (&entry.codes, &entry.term) {
            (Some(codes), Some(term)) if age < self.found_lifetime => {
                Some(AttributeLookup::Found {
                    codes: codes.iter().cloned().collect(),
                    term: term.clone(),
                })
            }
            (None, None) if age < self.not_found_lifetime => Some(AttributeLookup::NotFound),
            _ => None,
        }
    }

    fn store_found(&mut self, key: &CourseKey, codes: &HashSet<String>, term: &str) {
        let mut listed: Vec<String> = codes.iter().cloned().collect();
        listed.sort();
        self.entries.insert(
            key.to_string(),
            AttributeEntry {
                codes: Some(listed),
                term: Some(term.to_string()),
                checked_at: self.now,
            },
        );
        self.dirty = true;
    }

    fn store_missing(&mut self, key: &CourseKey) {
        self.entries.insert(
            key.to_string(),
            AttributeEntry {
                codes: None,
                term: None,
                checked_at: self.now,
            },
        );
        self.dirty = true;
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Ok(bytes) = std::fs::read(&self.file) else {
            return;
        };
        let Ok(stored) = serde_json::from_slice::<AttributeFile>(&bytes) else {
            return;
        };
        if stored.version != Self::VERSION {
            return;
        }
        self.entries = stored.entries.into_iter().collect();
    }

    fn save(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let stored = AttributeFile {
            version: Self::VERSION,
            entries: self
                .entries
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        };
        let Ok(bytes) = serde_json::to_vec(&stored) else {
            return;
        };
        if let Some(parent) = self.file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Another worker may read this file while it is being replaced.
        let tmp = self.file.with_extension("json.tmp");
        let _ = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &self.file));
    }
}

/// Pick the newest schedule with sections for this key, regardless of the open
/// search term. For duplicate terms keep the first (live) schedule.
pub fn from_loaded(key: &CourseKey, indexes: &[CatalogIndex]) -> Option<AttributeLookup> {
    let index = indexes
        .iter()
        .filter(|index| {
            index
                .sections_by_course
                .get(key)
                .is_some_and(|rows| !rows.is_empty())
        })
        .min_by_key(|index| std::cmp::Reverse(&index.catalog.term.code))?;
    let codes = index
        .course(key)
        .map(|course| course.attributes.iter().cloned().collect())
        .unwrap_or_default();
    Some(AttributeLookup::Found {
        codes,
        term: index.catalog.term.code.clone(),
    })
}

fn attribute_window(terms: &[Term], months: i32) -> Vec<Term> {
    let mut sorted = terms.to_vec();
    sorted.sort_by(|a, b| b.code.cmp(&a.code));
    let Some(newest) = sorted.first() else {
        return vec![];
    };
    let oldest = crate::offering::month_index(&newest.code) - months;
    sorted
        .into_iter()
        .filter(|term| crate::offering::month_index(&term.code) >= oldest)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coop_requires_a_catalog_name_or_standalone_uppercase_code() {
        for name in [
            "Capstone preparation",
            "Integrating knowledge",
            "ex",
            "EX_lab",
        ] {
            let note = format!("{name} is satisfied through co-op.");
            assert_eq!(satisfied_through_coop(&note), None, "{note}");
        }
        assert_eq!(
            satisfied_through_coop("The capstone experience is satisfied by a co-op."),
            Some(NuPath::Ce)
        );
        assert_eq!(
            satisfied_through_coop("Experience (EX) is satisfied with co-op."),
            Some(NuPath::Ex)
        );
    }
}
