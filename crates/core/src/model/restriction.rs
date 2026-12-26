//! Enrollment restrictions from Banner's per-section HTML.
//!
//! A section is CPS-only when its Must Levels list is only CPS levels, or its
//! Must Colleges list is only the College of Professional Studies. Cannot lists
//! never make a section CPS-only. Missing HTML stays unknown.

use serde::{Deserialize, Serialize};

pub const CPS_ONLY_NOTE: &str = "Restricted to CPS (College of Professional Studies) students";
pub const CPS_SOME_NOTE: &str = "Some sections are CPS only";

const CPS_LEVEL_PREFIX: &str = "CPS -";
const CPS_COLLEGE: &str = "College of Professional Studies";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RestrictionKind {
    Must,
    Cannot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollmentRestriction {
    pub kind: RestrictionKind,
    /// Banner category, such as `Levels` or `Colleges`.
    pub category: String,
    pub values: Vec<String>,
}

impl EnrollmentRestriction {
    pub fn is_levels(&self) -> bool {
        self.category.eq_ignore_ascii_case("Levels")
    }

    pub fn is_colleges(&self) -> bool {
        self.category.eq_ignore_ascii_case("Colleges")
    }
}

/// True when the loaded restriction list limits the section to CPS students.
pub fn is_cps_only(restrictions: &[EnrollmentRestriction]) -> bool {
    let mut levels = Vec::new();
    let mut colleges = Vec::new();
    for restriction in restrictions {
        if restriction.kind != RestrictionKind::Must {
            continue;
        }
        if restriction.is_levels() {
            levels.extend(restriction.values.iter().cloned());
        } else if restriction.is_colleges() {
            colleges.extend(restriction.values.iter().cloned());
        }
    }
    let levels_only = !levels.is_empty() && levels.iter().all(|value| is_cps_level(value));
    let colleges_only = !colleges.is_empty() && colleges.iter().all(|value| is_cps_college(value));
    levels_only || colleges_only
}

pub fn is_cps_level(value: &str) -> bool {
    value.trim().starts_with(CPS_LEVEL_PREFIX)
}

pub fn is_cps_college(value: &str) -> bool {
    let label = value.trim().to_ascii_lowercase();
    label == "cps"
        || label.starts_with("cps -")
        || label.starts_with("cps-")
        || label.contains("college of professional studies")
        || normalized_college(value).eq_ignore_ascii_case(CPS_COLLEGE)
}

fn normalized_college(value: &str) -> String {
    let bare = strip_parenthetical_code(value.trim());
    let mut out = format!(" {bare} ");
    for (from, to) in [
        (" Coll of ", " College of "),
        (" Col of ", " College of "),
        (" Coll ", " College "),
        (" Prof ", " Professional "),
    ] {
        out = out.replace(from, to);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_parenthetical_code(value: &str) -> &str {
    let Some(open) = value.rfind('(') else {
        return value;
    };
    let code = value[open + 1..].trim_end_matches(')').trim();
    if code.is_empty()
        || code.len() > 6
        || !code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return value;
    }
    value[..open].trim()
}

/// A single non-CPS section rules out a course-wide restriction.
/// Otherwise every section must be loaded before we can confirm it.
pub fn course_cps_only(flags: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut any = false;
    let mut unknown = false;
    for flag in flags {
        match flag {
            Some(false) => return Some(false),
            Some(true) => any = true,
            None => unknown = true,
        }
    }
    (any && !unknown).then_some(true)
}

/// Show a partial caption if any other section is unrestricted or still unknown.
pub fn cps_note(flags: impl IntoIterator<Item = Option<bool>>) -> Option<&'static str> {
    let mut any = false;
    let mut all = true;
    for flag in flags {
        any |= flag == Some(true);
        all &= flag == Some(true);
    }
    any.then_some(if all { CPS_ONLY_NOTE } else { CPS_SOME_NOTE })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_restrictions_never_confirm_a_course_wide_limit() {
        assert_eq!(course_cps_only([]), None);
        assert_eq!(cps_note([]), None);
        assert_eq!(course_cps_only([None, Some(true)]), None);
        assert_eq!(
            course_cps_only([None, Some(false), Some(true)]),
            Some(false)
        );
        assert_eq!(cps_note([None, Some(false)]), None);
    }

    #[test]
    fn college_labels_allow_codes_and_descriptions() {
        for label in [
            " cps ",
            "CPS-Graduate",
            "Cps - Online",
            "The College of Professional Studies (CP)",
        ] {
            assert!(is_cps_college(label), "{label}");
        }
        assert!(!is_cps_college("CPSA"));
        assert!(!is_cps_level("CPS"));
    }
}
