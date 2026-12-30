//! Never pass a password, token or cookie value to it.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use time::macros::format_description;
use time::{Date, Duration, Month, OffsetDateTime};

pub const LOG_DIR: &str = "logs";
pub const LOG_FILE: &str = "core.log";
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
    let message = message.replace(['\r', '\n'], " ");
    format!("{stamp} {level} {message}\n")
}

fn dated_name(day: Date) -> String {
    format!("core-{}.log", day.format(DATE_FORMAT).unwrap_or_default())
}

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
            if let Ok(text) = fs::read(&self.path)
                && let Ok(mut f) = OpenOptions::new().append(true).open(&dated)
                && f.write_all(&text).is_ok()
            {
                let _ = fs::remove_file(&self.path);
            }
        } else {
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
