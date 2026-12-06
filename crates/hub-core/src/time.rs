//! Timestamps as stored in the record files and the log: ISO 8601, UTC, milliseconds, `Z`.

use std::time::SystemTime;

use chrono::{DateTime, SecondsFormat, Utc};

/// For example `2026-12-20T08:00:00.000Z`.
pub fn format_time(t: SystemTime) -> String {
    DateTime::<Utc>::from(t).to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn now() -> String {
    format_time(SystemTime::now())
}

/// `None` when `s` is not an RFC 3339 timestamp.
pub fn parse_time(s: &str) -> Option<SystemTime> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| SystemTime::from(t.with_timezone(&Utc)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// `^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$`
    fn has_expected_shape(s: &str) -> bool {
        const SHAPE: &str = "dddd-dd-ddTdd:dd:dd.dddZ";
        s.len() == SHAPE.len()
            && s.chars().zip(SHAPE.chars()).all(|(c, p)| match p {
                'd' => c.is_ascii_digit(),
                _ => c == p,
            })
    }

    #[test]
    fn round_trips_within_a_millisecond() {
        let t = SystemTime::now();
        let s = format_time(t);
        assert!(has_expected_shape(&s), "{s}");
        let back = parse_time(&s).unwrap();
        let diff = t.duration_since(back).unwrap_or_else(|e| e.duration());
        assert!(diff < Duration::from_millis(1), "{diff:?}");
    }

    #[test]
    fn formats_a_known_instant() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_millis(1_797_753_600_000);
        assert_eq!(format_time(t), "2026-12-20T08:00:00.000Z");
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_time("yesterday"), None);
        assert_eq!(parse_time(""), None);
    }
}
