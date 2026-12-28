//! `logs/core.log`: one line per event, `2026-12-07T10:00:00Z INFO <message>` (UTC).
//! Never pass a password, token or cookie value to it.
//!
//! Rotated daily: before a line is written, a `core.log` last written on an earlier day (UTC)
//! becomes `core-<that day>.log`, and dated files more than [`KEEP_DAYS`] days old are deleted.
//! The day comes from the file's modification time, not from memory, so a restarted core and
//! the several `Log` values writing the same file agree on it. A day with no event leaves no file.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use time::macros::format_description;
use time::{Date, Duration, Month, OffsetDateTime};

pub const LOG_DIR: &str = "logs";
pub const LOG_FILE: &str = "core.log";
/// Dated files of this many days back are kept: one from exactly `KEEP_DAYS` days ago is deleted.
pub const KEEP_DAYS: i64 = 30;

const DATE_FORMAT: &[time::format_description::BorrowedFormatItem<'static>] =
    format_description!("[year]-[month]-[day]");

#[derive(Clone)]
pub struct Log {
    path: PathBuf,
}

pub fn format_line(at: OffsetDateTime, level: &str, message: &str) -> String {
    let stamp = at
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
        ))
        .unwrap_or_default();
    // One event per line, whatever the message holds.
    let message = message.replace(['\r', '\n'], " ");
    format!("{stamp} {level} {message}\n")
}

/// `core-2026-12-07.log`, the name `core.log` takes when the day is over.
fn dated_name(day: Date) -> String {
    format!("core-{}.log", day.format(DATE_FORMAT).unwrap_or_default())
}

/// The day in a dated name; `None` for any other file.
fn day_of(name: &str) -> Option<Date> {
    let day = name.strip_prefix("core-")?.strip_suffix(".log")?;
    let mut parts = day.splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let month = Month::try_from(m.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

impl Log {
    pub fn new(data_dir: &Path) -> Log {
        Log {
            path: data_dir.join(LOG_DIR).join(LOG_FILE),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn info(&self, message: &str) {
        self.write("INFO", message);
    }

    pub fn error(&self, message: &str) {
        self.write("ERROR", message);
    }

    fn write(&self, level: &str, message: &str) {
        self.write_at(OffsetDateTime::now_utc(), level, message);
    }

    /// A log that cannot be written is not worth failing a request for: every file error here
    /// is ignored, and the line still goes to `core.log` when rotating fails.
    fn write_at(&self, now: OffsetDateTime, level: &str, message: &str) {
        let line = format_line(now, level, message);
        let Some(dir) = self.path.parent() else {
            return;
        };
        let _ = fs::create_dir_all(dir);
        self.rotate(dir, now.date());
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }

    /// Moves a `core.log` from an earlier day aside, then deletes the dated files too old to keep.
    fn rotate(&self, dir: &Path, today: Date) {
        let Some(last) = fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| OffsetDateTime::from(t).date())
        else {
            return;
        };
        if last >= today {
            return;
        }
        let dated = dir.join(dated_name(last));
        if dated.exists() {
            // Another writer moved that day's file first and then wrote to a new `core.log`
            // before the day changed: keep both parts in the dated file.
            if let Ok(text) = fs::read(&self.path)
                && let Ok(mut f) = OpenOptions::new().append(true).open(&dated)
                && f.write_all(&text).is_ok()
            {
                let _ = fs::remove_file(&self.path);
            }
        } else {
            // Fails when another writer moved it a moment ago: nothing left to do then.
            let _ = fs::rename(&self.path, &dated);
        }
        self.prune(dir, today);
    }

    fn prune(&self, dir: &Path, today: Date) {
        let oldest_kept = today - Duration::days(KEEP_DAYS - 1);
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(day) = name.to_str().and_then(day_of)
                && day < oldest_kept
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests;
