use super::section::CourseKey;
use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Requisite {
    Course(CourseKey),
    Test { name: String, score: Option<f64> },
    And(Vec<Requisite>),
    Or(Vec<Requisite>),
}

impl Requisite {
    pub(crate) fn any_course(&self, matches: &impl Fn(&CourseKey) -> bool) -> bool {
        match self {
            Self::Course(key) => matches(key),
            Self::Test { .. } => false,
            Self::And(items) | Self::Or(items) => items.iter().any(|item| item.any_course(matches)),
        }
    }

    pub fn referenced_courses(&self) -> Vec<CourseKey> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        fn visit(
            r: &Requisite,
            seen: &mut std::collections::HashSet<CourseKey>,
            out: &mut Vec<CourseKey>,
        ) {
            match r {
                Requisite::Course(k) => {
                    if seen.insert(k.clone()) {
                        out.push(k.clone());
                    }
                }
                Requisite::Test { .. } => {}
                Requisite::And(items) | Requisite::Or(items) => {
                    items.iter().for_each(|i| visit(i, seen, out))
                }
            }
        }
        visit(self, &mut seen, &mut out);
        out
    }

    pub fn is_satisfied(
        &self,
        completed: &std::collections::HashSet<CourseKey>,
        assume_tests: bool,
    ) -> bool {
        match self {
            Requisite::Course(k) => completed.contains(k),
            Requisite::Test { .. } => assume_tests,
            Requisite::And(items) => items
                .iter()
                .all(|i| i.is_satisfied(completed, assume_tests)),
            Requisite::Or(items) => items
                .iter()
                .any(|i| i.is_satisfied(completed, assume_tests)),
        }
    }

    pub fn map_courses<F: Fn(&CourseKey) -> CourseKey>(&self, f: &F) -> Requisite {
        match self {
            Requisite::Course(k) => Requisite::Course(f(k)),
            Requisite::Test { .. } => self.clone(),
            Requisite::And(items) => {
                Requisite::And(items.iter().map(|i| i.map_courses(f)).collect())
            }
            Requisite::Or(items) => Requisite::Or(items.iter().map(|i| i.map_courses(f)).collect()),
        }
    }

    pub fn simplified(&self) -> Option<Requisite> {
        match self {
            Requisite::Course(_) | Requisite::Test { .. } => Some(self.clone()),
            Requisite::And(items) => flatten(items, true),
            Requisite::Or(items) => flatten(items, false),
        }
    }

    pub fn is_condition(&self) -> bool {
        matches!(self, Requisite::And(_) | Requisite::Or(_))
    }

    pub fn summary(&self) -> String {
        match self {
            Requisite::Course(k) => k.to_string(),
            Requisite::Test { name, score } => match score {
                Some(s) => {
                    let n = if (s - s.round()).abs() < 1e-9 {
                        format!("{}", *s as i64)
                    } else {
                        format!("{s}")
                    };
                    format!("{name} ({n})")
                }
                None => name.clone(),
            },
            Requisite::And(items) => items
                .iter()
                .map(|i| {
                    if i.is_condition() {
                        format!("({})", i.summary())
                    } else {
                        i.summary()
                    }
                })
                .collect::<Vec<_>>()
                .join(" and "),
            Requisite::Or(items) => items
                .iter()
                .map(|i| {
                    if i.is_condition() {
                        format!("({})", i.summary())
                    } else {
                        i.summary()
                    }
                })
                .collect::<Vec<_>>()
                .join(" or "),
        }
    }
}

fn flatten(items: &[Requisite], and: bool) -> Option<Requisite> {
    let mut flat = Vec::new();
    for item in items {
        if let Some(child) = item.simplified() {
            match (&child, and) {
                (Requisite::And(inner), true) | (Requisite::Or(inner), false) => {
                    flat.extend(inner.clone())
                }
                _ => flat.push(child),
            }
        }
    }
    match flat.len() {
        0 => None,
        1 => Some(flat.remove(0)),
        _ => Some(if and {
            Requisite::And(flat)
        } else {
            Requisite::Or(flat)
        }),
    }
}

impl Serialize for Requisite {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            Requisite::Course(k) => {
                map.serialize_entry("s", &k.subject)?;
                map.serialize_entry("n", &k.number)?;
            }
            Requisite::Test { name, score } => {
                map.serialize_entry("test", name)?;
                if let Some(score) = score {
                    map.serialize_entry("score", score)?;
                }
            }
            Requisite::And(items) => map.serialize_entry("and", items)?,
            Requisite::Or(items) => map.serialize_entry("or", items)?,
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Requisite {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Swift's decodeIfPresent checks keys in this order, regardless of JSON
        // field order. Null falls through. Only the chosen node must be valid.
        fn decode<E: de::Error>(node: &Value) -> Result<Requisite, E> {
            if !node.is_object() {
                return Err(E::custom("expected a requisite object"));
            }
            for kind in ["and", "or"] {
                if !node[kind].is_null() {
                    let items = node[kind]
                        .as_array()
                        .ok_or_else(|| E::custom(format!("expected an array for {kind}")))?;
                    let children = items.iter().map(decode).collect::<Result<_, E>>()?;
                    return Ok(if kind == "and" {
                        Requisite::And(children)
                    } else {
                        Requisite::Or(children)
                    });
                }
            }
            if !node["test"].is_null() {
                return Ok(Requisite::Test {
                    name: String::deserialize(&node["test"]).map_err(E::custom)?,
                    score: Option::<f64>::deserialize(&node["score"]).map_err(E::custom)?,
                });
            }
            Ok(Requisite::Course(CourseKey {
                subject: String::deserialize(&node["s"]).map_err(E::custom)?,
                number: String::deserialize(&node["n"]).map_err(E::custom)?,
            }))
        }
        decode(&Value::deserialize(deserializer)?)
    }
}
