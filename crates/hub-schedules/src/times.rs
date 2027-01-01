use croner::Cron;
use croner::parser::{CronParser, FixedTimeRule, Seconds, Year};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

#[cfg(test)]
mod tests;

const NOT_FIVE_FIELDS: &str = "\"cron\" has 5 fields: minute hour day month weekday. The shortest time between two runs is 1 minute.";
const NEVER: &str = "\"cron\" never comes.";
const BAD_AT: &str = "\"at\" must look like 2027-01-02T18:00.";
const AT_IS_OVER: &str = "\"at\" is already over.";

const AT_FORMAT: &str = "%Y-%m-%dT%H:%M";

const FIELDS: usize = 5;
const MONTH: usize = 3;
const WEEKDAY: usize = 4;
const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Cron(String),
    At(String),
}

fn parsed(cron: &str) -> Option<Cron> {
    let parser = CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .dom_and_dow(false)
        .fixed_time_rule(FixedTimeRule::All)
        .build();
    parser.parse(cron).ok()
}

fn names_of(field: usize) -> &'static [&'static str] {
    match field {
        MONTH => &MONTHS,
        WEEKDAY => &WEEKDAYS,
        _ => &[],
    }
}

fn is_readable(field: usize, part: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "*-/".contains(c);
    let mut words = part.split(|c: char| !c.is_ascii_alphabetic());
    let is_name = |word: &str| {
        let mut names = names_of(field).iter();
        word.is_empty() || names.any(|name| name.eq_ignore_ascii_case(word))
    };
    let mut alone = ["*"; FIELDS];
    alone[field] = part;
    part.chars().all(is_plain) && words.all(is_name) && parsed(&alone.join(" ")).is_some()
}

fn unreadable_part<'a>(fields: &[&'a str]) -> Option<&'a str> {
    let parts = fields.iter().enumerate();
    let mut parts = parts.flat_map(|(at, field)| field.split(',').map(move |part| (at, part)));
    let unreadable = parts.find(|(field, part)| !is_readable(*field, part));
    unreadable.map(|(_, part)| part)
}

fn instant(at: &str, zone: &TimeZone) -> Option<i64> {
    let at = DateTime::strptime(AT_FORMAT, at).ok()?;
    let at = zone.to_ambiguous_zoned_datetime(at).compatible().ok()?;
    Some(at.timestamp().as_second())
}

impl When {
    pub fn cron(text: &str, now: i64, zone: &TimeZone) -> Result<When, String> {
        let fields: Vec<&str> = text.split_whitespace().collect();
        if fields.len() != FIELDS {
            return Err(NOT_FIVE_FIELDS.to_string());
        }
        if let Some(part) = unreadable_part(&fields) {
            return Err(format!(
                "\"cron\" has a part this Hub can't read: \"{part}\"."
            ));
        }
        let when = When::Cron(text.to_string());
        when.next(now, zone).ok_or(NEVER)?;
        Ok(when)
    }

    pub fn at(text: &str, now: i64, zone: &TimeZone) -> Result<When, String> {
        let at = instant(text, zone).filter(|_| text.len() == "2027-01-02T18:00".len());
        if at.ok_or(BAD_AT)? <= now {
            return Err(AT_IS_OVER.to_string());
        }
        Ok(When::At(text.to_string()))
    }

    pub fn next(&self, after: i64, zone: &TimeZone) -> Option<i64> {
        match self {
            When::Cron(cron) => {
                let after = Timestamp::from_second(after).ok()?;
                let after = after.to_zoned_datetime(zone.clone());
                let next = parsed(cron)?.find_next_occurrence(&after, false).ok()?;
                Some(next.timestamp().as_second())
            }
            When::At(at) => instant(at, zone).filter(|at| *at > after),
        }
    }
}
