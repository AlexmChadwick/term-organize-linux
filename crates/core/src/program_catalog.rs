//! Public academic catalog pages, kept separately from plans and Banner term snapshots.
//! Call the network methods on a worker. Opening a saved audit only needs disk access.

use crate::model::*;
use crate::program_parser as parser;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const WEEK: f64 = 7.0 * 86400.0;
const MINIMUMS: &str = "undergraduate/university-academics/university-wide-requirements/";

#[derive(Serialize, Deserialize)]
struct Programs {
    fetched_at: f64,
    programs: Vec<CatalogProgram>,
}

#[derive(Clone)]
pub struct ProgramCatalog {
    directory: PathBuf,
    now: f64,
    get: fn(&str) -> Result<Option<String>, String>,
}

/// A missing page can mean that the edition just moved into the archive.
fn fetch(url: &str) -> Result<Option<String>, String> {
    match ureq::get(url).timeout(Duration::from_secs(30)).call() {
        Ok(response) if response.status() == 200 => response
            .into_string()
            .map(Some)
            .map_err(|_| "Could not read the catalog page.".into()),
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(ureq::Error::Status(code, _)) => Err(format!("Catalog returned HTTP {code}.")),
        _ => Err("Could not reach the catalog. Check your connection and try again.".into()),
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let temp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    fs::create_dir_all(path.parent().unwrap())
        .and_then(|()| fs::write(&temp, bytes))
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|e| {
            let _ = fs::remove_file(temp);
            format!("Could not save the catalog page: {e}")
        })
}

impl ProgramCatalog {
    pub fn new(data_dir: &Path, now: f64) -> Self {
        Self {
            directory: data_dir.join("program-catalog"),
            now,
            get: fetch,
        }
    }

    /// Supply a page source for offline fixtures. A missing page returns Ok(None).
    pub fn with_fetcher(mut self, get: fn(&str) -> Result<Option<String>, String>) -> Self {
        self.get = get;
        self
    }

    pub fn editions(&self, estimate: CatalogEditions) -> CatalogEditions {
        let saved: Option<CatalogEditions> = read(&self.directory.join("editions.json"));
        if let Some(editions) = &saved {
            if self.now - editions.fetched_at < WEEK {
                return editions.clone();
            }
        }
        self.refresh_editions().or(saved).unwrap_or(estimate)
    }

    fn refresh_editions(&self) -> Option<CatalogEditions> {
        let html = (self.get)(&format!("{}archive/", CatalogEditions::SITE)).ok()??;
        let mut archived = parser::archived_editions(&html);
        let current = parser::current_edition(&html).or_else(|| {
            archived
                .first()
                .map(|last| CatalogYear::new(last.start_year + 1))
        })?;
        archived.retain(|year| *year != current);
        let editions = CatalogEditions {
            current,
            archived,
            fetched_at: self.now,
            is_estimated: false,
        };
        let _ = write(&self.directory.join("editions.json"), &editions);
        Some(editions)
    }

    fn page(
        &self,
        editions: &CatalogEditions,
        year: CatalogYear,
        path: &str,
    ) -> Result<String, String> {
        // At rollover the old URL can serve the new edition instead of returning 404.
        let get = |editions: &CatalogEditions| {
            (self.get)(&editions.url(year, path)).map(|page| {
                page.filter(|html| {
                    parser::current_edition(html).is_none_or(|actual| actual == year)
                })
            })
        };
        if let Some(html) = get(editions)? {
            return Ok(html);
        }
        if let Some(latest) = self.refresh_editions() {
            if latest.base_url(year) != editions.base_url(year) {
                if let Some(html) = get(&latest)? {
                    return Ok(html);
                }
            }
        }
        Err(format!("Could not find this page in the {year} catalog."))
    }

    fn fresh(&self, editions: &CatalogEditions, year: CatalogYear, fetched_at: f64) -> bool {
        year != editions.current || self.now - fetched_at < WEEK
    }

    pub fn programs(
        &self,
        editions: &CatalogEditions,
        year: CatalogYear,
    ) -> Result<Vec<CatalogProgram>, String> {
        let file = self.directory.join(year.slug()).join("programs.json");
        let saved = read::<Programs>(&file).filter(|s| !s.programs.is_empty());
        if let Some(index) = &saved {
            if self.fresh(editions, year, index.fetched_at) {
                return Ok(index.programs.clone());
            }
        }
        let result = self.page(editions, year, "azindex/").and_then(|html| {
            let programs = parser::programs_from_az(&html);
            if programs.is_empty() {
                return Err(format!("Could not find any degree programs for {year}."));
            }
            let index = Programs {
                programs,
                fetched_at: self.now,
            };
            let _ = write(&file, &index);
            Ok(index.programs)
        });
        result.or_else(|message| saved.map(|s| s.programs).ok_or(message))
    }

    fn requirements_file(&self, year: CatalogYear, path: &str) -> PathBuf {
        let key = Sha256::digest(path.as_bytes());
        self.directory
            .join(year.slug())
            .join(format!("{key:x}.json"))
    }

    pub fn saved_requirements(&self, year: CatalogYear, path: &str) -> Option<ProgramRequirements> {
        read::<ProgramRequirements>(&self.requirements_file(year, path))
            .filter(|r| r.year == year && r.program.path == path && !r.sections.is_empty())
    }

    pub fn requirements(
        &self,
        editions: &CatalogEditions,
        year: CatalogYear,
        program: &CatalogProgram,
    ) -> Result<ProgramRequirements, String> {
        let file = self.requirements_file(year, &program.path);
        let saved = self.saved_requirements(year, &program.path);
        if let Some(mut copy) = saved.filter(|r| self.fresh(editions, year, r.fetched_at)) {
            if copy.universitywide.is_none() && program.level() == ProgramLevel::Undergraduate {
                copy.universitywide = self.minimums(editions, year, MINIMUMS);
                if copy.universitywide.is_some() {
                    let _ = write(&file, &copy);
                }
            }
            return Ok(copy);
        }
        let result = self.page(editions, year, &program.path).and_then(|html| {
            let mut requirements = parser::requirements_from_html(&html, year, program.clone())
                .ok_or("This page has no readable program requirements.")?;
            requirements.fetched_at = self.now;
            let link = parser::universitywide_link(&html);
            if link.is_some() || program.level() == ProgramLevel::Undergraduate {
                requirements.universitywide =
                    self.minimums(editions, year, link.as_deref().unwrap_or(MINIMUMS));
            }
            // A saved plan must still be auditable on the next offline launch.
            write(&file, &requirements)?;
            Ok(requirements)
        });
        result.or_else(|message| self.saved_requirements(year, &program.path).ok_or(message))
    }

    fn minimums(
        &self,
        editions: &CatalogEditions,
        year: CatalogYear,
        path: &str,
    ) -> Option<UniversitywideRequirements> {
        let file = self.directory.join(year.slug()).join("universitywide.json");
        let saved = read::<UniversitywideRequirements>(&file);
        if saved
            .as_ref()
            .is_some_and(|r| self.fresh(editions, year, r.fetched_at))
        {
            return saved;
        }
        let fresh = self
            .page(editions, year, path)
            .ok()
            .and_then(|html| parser::universitywide_requirements(&html));
        if let Some(mut minimums) = fresh {
            minimums.fetched_at = self.now;
            let _ = write(&file, &minimums);
            Some(minimums)
        } else {
            saved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str =
        r#"<a href="/archive/2024-2025/undergraduate/example/">Example, BS (Boston)</a>"#;
    const PAGE: &str = r#"<a href="/archive/2024-2025/undergraduate/universitywide-requirements/">Minimums</a>
        <h2>Concentration in Systems</h2><table class="sc_courselist">
        <tr><td class="codecol"><a class="bubblelink code">CS 3000</a></td><td>Example</td>
        <td class="hourscol">4</td></tr></table>"#;

    fn catalog() -> ProgramCatalog {
        let mut catalog = ProgramCatalog::new(&std::env::temp_dir(), 1000.0);
        catalog.directory = catalog
            .directory
            .with_file_name(format!("catalog-{}", Uuid::new_v4()));
        catalog.get = |url| {
            let page = match url.strip_prefix(CatalogEditions::SITE).unwrap() {
                "archive/" => "Academic Catalog 2025-26 /archive/2024-2025/",
                "archive/2024-2025/azindex/" | "azindex/" => INDEX,
                "archive/2024-2025/undergraduate/example/" | "undergraduate/example/" => PAGE,
                "archive/2024-2025/undergraduate/universitywide-requirements/" => {
                    "<p>Minimum of 128 total semester hours</p>"
                }
                "undergraduate/universitywide-requirements/" => {
                    "<p>Minimum of 130 total semester hours</p>"
                }
                other => panic!("unexpected URL: {other}"),
            };
            Ok(Some(page.into()))
        };
        catalog
    }

    #[test]
    fn each_edition_keeps_its_own_programs_and_minimums_offline() {
        let mut repo = catalog();
        let editions = repo.editions(CatalogEditions::estimated(2024, 7));
        assert_eq!(editions.current.start_year, 2025);
        assert_eq!(editions.archived, [CatalogYear::new(2024)]);
        for pass in 0..2 {
            for year in editions.all() {
                let programs = repo.programs(&editions, year).unwrap();
                let requirements = repo.requirements(&editions, year, &programs[0]).unwrap();
                assert_eq!(requirements.year, year);
                assert_eq!(
                    requirements.concentrations()[0].concentration_name(),
                    "Systems"
                );
                let expected = if year == editions.current {
                    130.0
                } else {
                    128.0
                };
                assert_eq!(
                    requirements.universitywide.unwrap().total_hours,
                    Some(expected)
                );
            }
            if pass == 0 {
                repo.now += WEEK - 1.0;
                repo.get = |_| panic!("fresh copy should avoid network access");
                assert_eq!(repo.editions(CatalogEditions::estimated(2030, 7)), editions);
            }
        }
        repo.now += 1.0;
        repo.get = |url| {
            assert!(!url.contains("archive/2024-2025/"));
            Err("offline".into())
        };
        assert_eq!(repo.editions(CatalogEditions::estimated(2030, 7)), editions);
        for year in editions.all() {
            let programs = repo.programs(&editions, year).unwrap();
            assert_eq!(
                repo.requirements(&editions, year, &programs[0])
                    .unwrap()
                    .year,
                year
            );
        }
        fs::remove_dir_all(repo.directory).unwrap();
    }

    #[test]
    fn after_a_week_refreshes_current_pages_and_preserves_saved_rules_on_parse_failure() {
        let mut repo = catalog();
        let editions = repo.editions(CatalogEditions::estimated(2025, 7));
        let year = editions.current;
        let program = repo.programs(&editions, year).unwrap().remove(0);
        let saved = repo.requirements(&editions, year, &program).unwrap();
        repo.now += WEEK;
        repo.get = |url| {
            Ok(Some(if url.ends_with("azindex/") {
                INDEX.replace("Boston", "London")
            } else {
                "<p>Page unavailable</p>".into()
            }))
        };
        assert_eq!(
            repo.programs(&editions, year).unwrap()[0]
                .campus()
                .as_deref(),
            Some("London")
        );
        assert_eq!(repo.requirements(&editions, year, &program).unwrap(), saved);
        let mut other = program;
        other.path.push_str("other/");
        assert!(repo.requirements(&editions, year, &other).is_err());
        assert!(repo.saved_requirements(year, &other.path).is_none());
        fs::remove_dir_all(repo.directory).unwrap();
    }

    #[test]
    fn retries_the_archive_after_rollover_without_mislabeling_the_new_edition() {
        let mut repo = catalog();
        repo.get = |url| match url.strip_prefix(CatalogEditions::SITE).unwrap() {
            "azindex/" => Ok(Some(format!(
                "Academic Catalog 2025-26 {}",
                INDEX.replace("Example", "New")
            ))),
            "archive/" => Ok(Some("/archive/2024-2025/".into())),
            "archive/2024-2025/azindex/" => Ok(Some(INDEX.into())),
            _ => panic!("{url}"),
        };
        let estimate = CatalogEditions::estimated(2024, 8);
        let programs = repo.programs(&estimate, estimate.current).unwrap();
        assert_eq!(programs[0].name(), "Example");
        assert_eq!(repo.editions(estimate).current.start_year, 2025);
        fs::remove_dir_all(repo.directory).unwrap();
    }

    #[test]
    fn missing_indexes_are_retryable_and_estimates_are_never_cached_as_fact() {
        let mut repo = catalog();
        repo.get = |_| Ok(None);
        let estimate = CatalogEditions::estimated(2026, 1);
        assert_eq!(repo.editions(estimate.clone()), estimate);
        assert!(repo.programs(&estimate, estimate.current).is_err());
        assert!(!repo.directory.exists());
        repo.get = |_| Ok(Some(INDEX.into()));
        assert_eq!(repo.programs(&estimate, estimate.current).unwrap().len(), 1);
        fs::remove_dir_all(repo.directory).unwrap();
    }

    #[test]
    #[ignore = "contacts the live academic catalog"]
    fn live_program_index_and_requirements() {
        let mut repo = catalog();
        repo.get = fetch;
        let editions = repo.editions(CatalogEditions::estimated(2026, 7));
        assert!(!editions.is_estimated);
        assert!(!editions.archived.is_empty());
        let programs = repo.programs(&editions, editions.current).unwrap();
        let program = programs
            .iter()
            .find(|p| p.path == crate::banner::DEFAULT_CATALOG_PATH)
            .unwrap();
        let requirements = repo
            .requirements(&editions, editions.current, program)
            .unwrap();
        assert!(!requirements.sections.is_empty());
        assert!(requirements.universitywide.is_some());
        fs::remove_dir_all(repo.directory).unwrap();
    }
}
