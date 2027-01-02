//! Choices in the degree requirements dialog. Suggestions never change a plan on their own.

use crate::model::*;
use crate::program_parser::suggested_programs;

pub fn suggested_year(completed_credits: f64, editions: &CatalogEditions) -> CatalogYear {
    let years_done = (completed_credits.max(0.0) / 32.0) as i32;
    let guess = CatalogYear::new(editions.current.start_year.saturating_sub(years_done));
    if editions.contains(guess) {
        guess
    } else {
        *editions.all().last().unwrap_or(&editions.current)
    }
}

/// Move matches for the audit's degree code to the top. A code can name multiple
/// programs, so only select one automatically when they differ by campus alone.
pub struct ProgramChoices {
    pub programs: Vec<CatalogProgram>,
    pub suggested: usize,
    pub selected: Option<usize>,
}

impl ProgramChoices {
    pub fn new(
        mut programs: Vec<CatalogProgram>,
        audit_code: Option<&str>,
        previous: Option<&CatalogProgram>,
    ) -> Self {
        let mut matches = suggested_programs(audit_code, &programs);
        let suggested = matches.len();
        let suggestion = matches.first().and_then(|first| {
            let name = first.name();
            matches.iter().all(|p| p.name() == name).then_some(0)
        });
        programs.retain(|p| !matches.iter().any(|m| m.path == p.path));
        programs.sort_by_key(|program| program.level() as u8);
        matches.extend(programs);
        let selected = if let Some(previous) = previous {
            let title = previous.title_without_campus();
            matches
                .iter()
                .position(|p| p.path == previous.path)
                .or_else(|| {
                    matches
                        .iter()
                        .position(|p| p.title_without_campus() == title)
                })
        } else {
            suggestion
        };
        Self {
            programs: matches,
            suggested,
            selected,
        }
    }
}

/// A heading can change from "Systems Concentration" to "Concentration in Systems".
/// Match the saved section ID first, then its display name.
pub fn concentration<'a>(
    requirements: &'a ProgramRequirements,
    id: Option<&str>,
    previous_name: Option<&str>,
) -> Option<&'a RequirementSection> {
    let id = id?;
    let sections = requirements.concentrations();
    sections.iter().copied().find(|s| s.id == id).or_else(|| {
        let name = previous_name?;
        sections
            .into_iter()
            .find(|s| s.concentration_name() == name)
    })
}

/// Retain the Linux path entry for programs missing from the index, scoped to the
/// selected edition. Never treat an arbitrary file or URL as a catalog request.
pub fn program_path(input: &str, year: CatalogYear) -> Option<String> {
    validated_program_path(input, Some(year))
}

/// Older Linux downloads all carried the same year. Use the archive's own
/// edition to strip its prefix without changing the plan's selected year.
pub fn legacy_program_path(input: &str) -> Option<String> {
    validated_program_path(input, None)
}

fn validated_program_path(input: &str, selected_year: Option<CatalogYear>) -> Option<String> {
    // A fragment names a place on the page, not a different program.
    let input = input.split('#').next().unwrap_or_default().trim();
    let path = input
        .strip_prefix(CatalogEditions::SITE)
        .or_else(|| input.strip_prefix("http://catalog.northeastern.edu/"))
        .unwrap_or(input)
        .trim_matches('/');
    let relative = if let Some(archived) = path.strip_prefix("archive/") {
        let (edition, relative) = archived.split_once('/')?;
        let year = selected_year.or_else(|| CatalogYear::parse(edition))?;
        (edition == year.slug()).then_some(relative)?
    } else {
        path
    };
    if !(relative.starts_with("undergraduate/") || relative.starts_with("graduate/"))
        || !relative.split('/').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    {
        return None;
    }
    Some(format!("{relative}/"))
}

pub fn configure(
    plan: &mut DegreePlan,
    requirements: Option<&ProgramRequirements>,
    chosen: Option<&str>,
) {
    plan.catalog_year = requirements.map(|r| r.year.start_year);
    plan.catalog_program_path = requirements.map(|r| r.program.path.clone());
    plan.catalog_program_title = requirements.map(|r| r.program.title_without_campus());
    plan.concentration_id = requirements
        .and_then(|r| concentration(r, chosen, None))
        .map(|s| s.id.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn program(title: &str, path: &str) -> CatalogProgram {
        CatalogProgram {
            title: title.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    fn suggests_available_years_from_whole_years_of_completed_credit() {
        let editions = CatalogEditions::estimated(2026, 3);
        for (credits, expected) in [(-1.0, 2025), (31.9, 2025), (64.0, 2023), (400.0, 2016)] {
            assert_eq!(suggested_year(credits, &editions).start_year, expected);
        }
    }

    #[test]
    fn suggests_one_program_across_campuses_but_leaves_ambiguous_degrees_open() {
        let mut programs = vec![
            program("Other, MS", "graduate/other/"),
            program("Example, BS (London)", "undergraduate/london/"),
            program("Example, BS (Boston)", "undergraduate/boston/"),
        ];
        let choices = ProgramChoices::new(programs.clone(), Some("EX-B-BS"), None);
        assert_eq!(choices.selected, Some(0));
        assert_eq!(choices.suggested, 2);
        assert_eq!(choices.programs[0].campus().as_deref(), Some("Boston"));
        assert_eq!(choices.programs.len(), 3);
        programs.push(program("Another, BS", "undergraduate/another/"));
        let choices = ProgramChoices::new(programs, Some("bs"), None);
        assert_eq!(choices.suggested, 3);
        assert_eq!(choices.selected, None);
    }

    #[test]
    fn changing_year_matches_path_then_title_without_replacing_an_explicit_choice() {
        let programs = vec![
            program("Example, BS (Boston)", "undergraduate/new/"),
            program("Example, BS (London)", "undergraduate/london/"),
        ];
        let selected =
            |previous| ProgramChoices::new(programs.clone(), Some("BS"), Some(&previous)).selected;
        assert_eq!(
            selected(program("Old title", "undergraduate/london/")),
            Some(1)
        );
        assert_eq!(
            selected(program("Example, BS", "undergraduate/old/")),
            Some(0)
        );
        assert_eq!(
            selected(program("Different, BA", "undergraduate/other/")),
            None
        );
    }

    #[test]
    fn paths_are_scoped_to_the_chosen_edition_and_site() {
        let year = CatalogYear::new(2024);
        let expected = "undergraduate/example/";
        for path in [
            "/undergraduate/example",
            "https://catalog.northeastern.edu/archive/2024-2025/undergraduate/example/",
            "http://catalog.northeastern.edu/undergraduate/example/",
            "http://catalog.northeastern.edu/archive/2024-2025/undergraduate/example/",
        ] {
            assert_eq!(program_path(path, year).as_deref(), Some(expected));
            assert_eq!(legacy_program_path(path).as_deref(), Some(expected));
        }
        for archived in [
            "archive/2023-2024/undergraduate/example/",
            "http://catalog.northeastern.edu/archive/2023-2024/undergraduate/example/",
        ] {
            assert_eq!(program_path(archived, year), None);
            assert_eq!(legacy_program_path(archived).as_deref(), Some(expected));
        }
        // A copied link can carry the page's open tab as a fragment.
        for path in [
            "undergraduate/example/#programrequirementstext",
            "undergraduate/example#programrequirementstext",
            "https://catalog.northeastern.edu/undergraduate/example/#text",
            "http://catalog.northeastern.edu/undergraduate/example/#text",
        ] {
            assert_eq!(program_path(path, year).as_deref(), Some(expected));
            assert_eq!(legacy_program_path(path).as_deref(), Some(expected));
        }
        let archived = "archive/2023-2024/undergraduate/example/#programrequirementstext";
        assert_eq!(program_path(archived, year), None);
        assert_eq!(
            program_path(archived, CatalogYear::new(2023)).as_deref(),
            Some(expected)
        );
        assert_eq!(legacy_program_path(archived).as_deref(), Some(expected));
        for path in [
            "#programrequirementstext",
            "https://example.org/undergraduate/example/#text",
            "http://example.org/undergraduate/example/",
            "http://catalog.northeastern.edu.example.org/undergraduate/example/",
            "http://catalog.northeastern.edu/undergraduate/../invalid/",
            "http://catalog.northeastern.edu/graduate/example/?data=1",
            "undergraduate/../invalid/#text",
            "graduate/example/?data=1#text",
            "https://example.org/undergraduate/example/",
            "https://example.org/archive/2023-2024/undergraduate/example/",
            "archive/2023-2025/undergraduate/example/",
            "archive/2023-2024/undergraduate/../invalid/",
            "undergraduate/../invalid/",
            "graduate/example/?data=1",
            "/tmp/file",
        ] {
            assert_eq!(program_path(path, year), None);
            assert_eq!(legacy_program_path(path), None);
        }
    }

    #[test]
    fn reconciles_concentrations_and_keeps_waivers_when_disabling_checks() {
        let requirements = ProgramRequirements {
            year: CatalogYear::new(2024),
            program: program("Example, BS (Boston)", "undergraduate/example/"),
            sections: vec![RequirementSection {
                id: "systems-concentration".into(),
                title: "Systems Concentration".into(),
                is_concentration: true,
                groups: vec![],
                notes: vec![],
            }],
            total_hours: None,
            fetched_at: 0.0,
            course_titles: Default::default(),
            universitywide: None,
        };
        let selected = concentration(&requirements, Some("old-id"), Some("Systems")).unwrap();
        assert_eq!(selected.id, "systems-concentration");
        assert!(concentration(&requirements, Some("old-id"), Some("Other")).is_none());
        let mut plan = DegreePlan {
            substitutions: vec![RequirementSubstitution {
                id: Uuid::new_v4(),
                rule_id: "rule".into(),
                rule_title: "Rule".into(),
                change: SubstitutionChange::Waive,
                note: String::new(),
                approved_on: None,
                created_at: None,
            }],
            ..DegreePlan::default()
        };
        let original = plan.clone();
        configure(&mut plan, Some(&requirements), Some(&selected.id));
        assert_eq!(plan.catalog_program_title.as_deref(), Some("Example, BS"));
        assert_eq!(plan.catalog_year, Some(2024));
        assert_eq!(
            plan.concentration_id.as_deref(),
            Some("systems-concentration")
        );
        configure(&mut plan, Some(&requirements), Some("gone"));
        assert_eq!(plan.concentration_id, None);
        configure(&mut plan, None, None);
        assert_eq!(plan, original);
    }
}
