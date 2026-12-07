//! `logs/core.log`: one line per event, `2026-12-07T10:00:00Z INFO <message>` (UTC).
//! Never pass a password, token or cookie value to it.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use time::OffsetDateTime;
use time::macros::format_description;

pub const LOG_DIR: &str = "logs";
pub const LOG_FILE: &str = "core.log";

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

    /// A log that cannot be written is not worth failing a request for.
    fn write(&self, level: &str, message: &str) {
        let line = format_line(OffsetDateTime::now_utc(), level, message);
        if let Some(dir) = self.path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn line_format() {
        assert_eq!(
            format_line(datetime!(2026-12-07 10:00:00.5 UTC), "INFO", "Started."),
            "2026-12-07T10:00:00Z INFO Started.\n"
        );
    }

    #[test]
    fn newlines_stay_on_one_line() {
        assert_eq!(
            format_line(datetime!(2026-12-07 10:00:00 UTC), "ERROR", "a\nb\r\nc"),
            "2026-12-07T10:00:00Z ERROR a b  c\n"
        );
    }

    #[test]
    fn appends_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path());
        log.info("one");
        log.error("two");
        let text = fs::read_to_string(log.path()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("Z INFO one"), "{text}");
        assert!(lines[1].ends_with("Z ERROR two"), "{text}");
    }
}
