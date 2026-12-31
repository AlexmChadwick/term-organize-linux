//! An empty field clears a filter. Bad input should leave the active value intact.
use super::*;

pub(super) fn parse_clock(text: &str) -> Option<i32> {
    let text = text.trim();
    let (hour, minute) = if let Some((hour, minute)) = text.split_once(':') {
        (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?)
    } else {
        let number = text.parse::<u32>().ok()?;
        if number <= 24 && text.len() <= 2 {
            (number, 0)
        } else if (3..=4).contains(&text.len()) {
            (number / 100, number % 100)
        } else {
            return None;
        }
    };
    if hour > 24 || minute >= 60 || (hour == 24 && minute != 0) {
        return None;
    }
    Some((hour * 60 + minute) as i32)
}

pub(super) fn optional_clock(text: &str) -> Result<Option<i32>, &'static str> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    parse_clock(text)
        .map(Some)
        .ok_or("Enter a time like 9:00 or 17:30, or leave it blank.")
}

pub(super) fn optional_number(
    text: &str,
    range: std::ops::RangeInclusive<i32>,
) -> Result<Option<i32>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<i32>()
        .ok()
        .filter(|value| range.contains(value))
        .map(Some)
        .ok_or_else(|| {
            format!(
                "Enter a whole number from {} to {}.",
                range.start(),
                range.end()
            )
        })
}

pub(super) enum Filter {
    Paths,
    Level,
    Credits,
    After,
    Before,
}

impl Filter {
    pub(super) fn apply(&self, filters: &mut SearchFilters, text: &str) -> Result<(), String> {
        let text = text.trim();
        match self {
            Self::Paths => {
                let paths = text
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|part| !part.is_empty())
                    .map(NuPath::from_short)
                    .collect::<Option<HashSet<_>>>()
                    .filter(|paths| text.is_empty() || !paths.is_empty())
                    .ok_or("Enter NUpath codes like WI, separated by commas.")?;
                filters.nupaths = paths;
            }
            Self::Level => filters.levels = optional_number(text, 0..=9)?.into_iter().collect(),
            Self::Credits => {
                let lower = text.strip_suffix('+');
                let credits = if text.is_empty() {
                    None
                } else {
                    Some(
                        lower
                            .unwrap_or(text)
                            .parse::<f64>()
                            .ok()
                            .filter(|value| value.is_finite() && *value >= 0.0)
                            .ok_or("Enter credits like 4 or 3+.")?,
                    )
                };
                filters.min_credits = credits;
                filters.max_credits = credits.filter(|_| lower.is_none());
            }
            Self::After => filters.starts_after = optional_clock(text)?,
            Self::Before => filters.ends_before = optional_clock(text)?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_accepts_hours_and_compact_times_without_rolling_over() {
        for (text, minutes) in [
            (" 9 ", 540),
            ("009", 9),
            ("930", 570),
            ("17:30", 1050),
            ("24:00", 1440),
        ] {
            assert_eq!(optional_clock(text), Ok(Some(minutes)), "{text}");
        }
        assert_eq!(optional_clock(" "), Ok(None));
        for bad in [
            "-1",
            "9:99",
            "24:01",
            "2460",
            "2147483647:00",
            "999999999999",
        ] {
            assert!(optional_clock(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn invalid_filters_keep_previous_values_and_blanks_clear_them() {
        let mut filters = SearchFilters::default();
        for (filter, good, bad) in [
            (Filter::Paths, "wi", "WI,wrong"),
            (Filter::Level, "3", "10"),
            (Filter::Credits, "3+", "NaN"),
            (Filter::After, "8", "8:60"),
            (Filter::Before, "17:00", "25:00"),
        ] {
            filter.apply(&mut filters, good).unwrap();
            let previous = filters.clone();
            assert!(filter.apply(&mut filters, bad).is_err());
            assert_eq!(filters, previous);
            filter.apply(&mut filters, "").unwrap();
            assert_eq!(filters, SearchFilters::default());
        }
    }

    #[test]
    fn exact_credits_and_minimum_credits_have_distinct_bounds() {
        let mut filters = SearchFilters::default();
        Filter::Credits.apply(&mut filters, "2.5").unwrap();
        assert_eq!(
            (filters.min_credits, filters.max_credits),
            (Some(2.5), Some(2.5))
        );
        Filter::Credits.apply(&mut filters, "3+").unwrap();
        assert_eq!(
            (filters.min_credits, filters.max_credits),
            (Some(3.0), None)
        );
        for bad in ["-1", "inf", "NaN+", "+"] {
            assert!(Filter::Credits.apply(&mut filters, bad).is_err());
        }
    }
}
