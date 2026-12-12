//! Playwright's JSON report of a `cargo xtask e2e` run (`target/e2e-report.json`, written by the
//! `json` reporter in `web/playwright.config.ts`), read into what the run's report shows: the
//! number of tests, the tests that finished with their names, places and times, and how long the
//! tests themselves took.
//!
//! The fields read are those of Playwright 1.65.2's `JSONReport`
//! (`web/node_modules/playwright/types/testReporter.d.ts`): the four counts in `stats`, and down
//! the `suites` tree each suite's `title`, `specs` and `suites`, each spec's `title`, `file`,
//! `line` and `tests[].results[]`, and each result's `status`, `startTime` and `duration`. A
//! missing field or one of the wrong type makes the report unreadable, with the field named.

// Nothing calls this module outside its tests until it is hooked up to `cargo xtask e2e`.
#![cfg_attr(not(test), allow(dead_code))]

use serde_json::Value;

/// How many of the slowest tests the report lists.
pub const SLOWEST: usize = 10;

/// A test that finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    /// The titles of the suites it is in below the file's, then its own, joined by ` › `.
    pub name: String,
    /// `<file name>:<line>`.
    pub location: String,
    /// Its last result's duration, in milliseconds.
    pub ms: u64,
}

/// What the run's report is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// `stats.expected + stats.unexpected + stats.flaky + stats.skipped`.
    pub total: u64,
    /// The tests whose last result is `passed`, `failed` or `timedOut`, in the report's order.
    pub finished: Vec<Test>,
    /// From the earliest result's start to the latest result's end, in milliseconds (0 when
    /// there is no result). Leaves out starting the workers and the cores, unlike
    /// `stats.duration`.
    pub e2e_ms: u64,
}

impl Report {
    /// The [`SLOWEST`] finished tests that took longest (all of them when fewer finished),
    /// longest first; tests of the same time stay in the report's order.
    pub fn slowest(&self) -> Vec<&Test> {
        let mut tests: Vec<&Test> = self.finished.iter().collect();
        // A stable sort keeps the report's order among equal times.
        tests.sort_by_key(|t| std::cmp::Reverse(t.ms));
        tests.truncate(SLOWEST);
        tests
    }
}

/// Reads a report from the text of `target/e2e-report.json`; the error says what is wrong.
pub fn parse(json: &str) -> Result<Report, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let mut total = 0u64;
    for key in ["expected", "unexpected", "flaky", "skipped"] {
        let n = value
            .get("stats")
            .and_then(|stats| stats.get(key))
            .and_then(Value::as_u64)
            .ok_or_else(|| bad(&format!("stats.{key}")))?;
        total += n;
    }
    let suites = array(&value, "suites", "suites")?;
    let mut walk = Walk {
        finished: Vec::new(),
        first_start: None,
        last_end: None,
    };
    for (i, suite) in suites.iter().enumerate() {
        walk.suite(suite, &format!("suites[{i}]"), None)?;
    }
    let e2e_ms = match (walk.first_start, walk.last_end) {
        (Some(start), Some(end)) => u64::try_from(end.saturating_sub(start)).unwrap_or(0),
        _ => 0,
    };
    Ok(Report {
        total,
        finished: walk.finished,
        e2e_ms,
    })
}

/// The reason for a field that is missing or of the wrong type.
fn bad(path: &str) -> String {
    format!("{path} is missing or not what Playwright writes")
}

fn array<'a>(value: &'a Value, key: &str, path: &str) -> Result<&'a Vec<Value>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| bad(path))
}

fn string<'a>(value: &'a Value, key: &str, path: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(path))
}

/// A duration in whole milliseconds; a fractional one is rounded.
fn millis(value: &Value, path: &str) -> Result<u64, String> {
    let duration = value.get("duration").ok_or_else(|| bad(path))?;
    if let Some(ms) = duration.as_u64() {
        return Ok(ms);
    }
    match duration.as_f64() {
        Some(ms) if ms >= 0.0 && ms.is_finite() => Ok(ms.round() as u64),
        _ => Err(bad(path)),
    }
}

/// What walking the suites gathers.
struct Walk {
    finished: Vec<Test>,
    first_start: Option<i64>,
    last_end: Option<i64>,
}

impl Walk {
    /// A suite: its specs, then its suites. `names` are the titles of the suites above it, not
    /// counting the file's: `None` for an outermost suite, which is a file, whose title is not
    /// part of the names.
    fn suite(&mut self, suite: &Value, path: &str, names: Option<&[&str]>) -> Result<(), String> {
        let title = string(suite, "title", &format!("{path}.title"))?;
        // The names of what is in this suite.
        let inner: Vec<&str> = match names {
            None => Vec::new(),
            Some(names) => names.iter().copied().chain([title]).collect(),
        };
        for (i, spec) in array(suite, "specs", &format!("{path}.specs"))?
            .iter()
            .enumerate()
        {
            self.spec(spec, &format!("{path}.specs[{i}]"), &inner)?;
        }
        // `suites` is optional: none is the same as an empty list.
        if let Some(children) = suite.get("suites") {
            let children = children
                .as_array()
                .ok_or_else(|| bad(&format!("{path}.suites")))?;
            for (i, child) in children.iter().enumerate() {
                self.suite(child, &format!("{path}.suites[{i}]"), Some(&inner))?;
            }
        }
        Ok(())
    }

    fn spec(&mut self, spec: &Value, path: &str, names: &[&str]) -> Result<(), String> {
        let title = string(spec, "title", &format!("{path}.title"))?;
        let file = string(spec, "file", &format!("{path}.file"))?;
        let line = spec
            .get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad(&format!("{path}.line")))?;
        // Playwright writes the file relative to the test folder; only its name is shown.
        let file_name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let mut name: Vec<&str> = names.to_vec();
        name.push(title);
        // One test for each project the spec runs in.
        for (t, test) in array(spec, "tests", &format!("{path}.tests"))?
            .iter()
            .enumerate()
        {
            let test_path = format!("{path}.tests[{t}]");
            let results = array(test, "results", &format!("{test_path}.results"))?;
            let mut last = None;
            for (r, result) in results.iter().enumerate() {
                let result_path = format!("{test_path}.results[{r}]");
                let start_path = format!("{result_path}.startTime");
                let start = parse_time(string(result, "startTime", &start_path)?)
                    .ok_or_else(|| bad(&start_path))?;
                let ms = millis(result, &format!("{result_path}.duration"))?;
                let status = match result.get("status") {
                    None | Some(Value::Null) => None,
                    Some(status) => Some(
                        status
                            .as_str()
                            .ok_or_else(|| bad(&format!("{result_path}.status")))?,
                    ),
                };
                let end = start.saturating_add(i64::try_from(ms).unwrap_or(i64::MAX));
                self.first_start = Some(self.first_start.map_or(start, |s| s.min(start)));
                self.last_end = Some(self.last_end.map_or(end, |e| e.max(end)));
                last = Some((status, ms));
            }
            // A retried test counts by its last result.
            if let Some((Some("passed" | "failed" | "timedOut"), ms)) = last {
                self.finished.push(Test {
                    name: name.join(" \u{203a} "),
                    location: format!("{file_name}:{line}"),
                    ms,
                });
            }
        }
        Ok(())
    }
}

/// Milliseconds since 1970 of a time as JavaScript's `Date.toISOString()` writes it,
/// `YYYY-MM-DDTHH:MM:SS.sssZ` (any number of fraction digits, or none); `None` for anything else.
pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date_parts = date.split('-');
    let year = number(date_parts.next()?, 4)?;
    let month = number(date_parts.next()?, 2)?;
    let day = number(date_parts.next()?, 2)?;
    if date_parts.next().is_some() {
        return None;
    }
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    let mut clock_parts = clock.split(':');
    let hour = number(clock_parts.next()?, 2)?;
    let minute = number(clock_parts.next()?, 2)?;
    let second = number(clock_parts.next()?, 2)?;
    if clock_parts.next().is_some() {
        return None;
    }
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut ms = 0;
    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // The first three digits are the milliseconds; more are dropped, fewer padded.
        let digits: String = fraction.chars().chain("000".chars()).take(3).collect();
        ms = digits.parse::<i64>().ok()?;
    }
    let days = days_from_civil(year, month, day);
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + ms)
}

/// The digits of a field of `len` digits.
fn number(text: &str, len: usize) -> Option<i64> {
    if text.len() != len || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests;
