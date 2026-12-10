use std::fs::File;
use std::time::SystemTime;

use time::macros::{date, datetime};

use super::*;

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

#[test]
fn dated_names_round_trip() {
    assert_eq!(dated_name(date!(2026 - 12 - 07)), "core-2026-12-07.log");
    assert_eq!(day_of("core-2026-12-07.log"), Some(date!(2026 - 12 - 07)));
    for other in [
        "core.log",
        "core-2026-12-07.txt",
        "core-2026-13-01.log",
        "core-2026-1-07.log",
        "other-2026-12-07.log",
        "core-2026-12-07-x.log",
    ] {
        assert_eq!(day_of(other), None, "{other}");
    }
}

/// A log in a temp folder whose `core.log` holds `text`, last written at `at`.
fn log_written_at(text: &str, at: OffsetDateTime) -> (tempfile::TempDir, Log) {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    fs::create_dir_all(log.path().parent().unwrap()).unwrap();
    fs::write(log.path(), text).unwrap();
    set_modified(log.path(), at);
    (dir, log)
}

fn set_modified(path: &Path, at: OffsetDateTime) {
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::from(at)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn same_day_keeps_appending() {
    let (_dir, log) = log_written_at("old\n", datetime!(2026-12-07 00:00:01 UTC));
    log.write_at(datetime!(2026-12-07 23:59:59 UTC), "INFO", "late");
    let logs = log.path().parent().unwrap();
    assert_eq!(names(logs), ["core.log"]);
    let text = fs::read_to_string(log.path()).unwrap();
    assert!(
        text.starts_with("old\n") && text.ends_with("INFO late\n"),
        "{text}"
    );
}

#[test]
fn a_new_day_moves_the_old_file_aside() {
    let (_dir, log) = log_written_at("yesterday\n", datetime!(2026-12-06 23:59:59 UTC));
    log.write_at(datetime!(2026-12-07 00:00:00 UTC), "INFO", "today");
    let logs = log.path().parent().unwrap();
    assert_eq!(names(logs), ["core-2026-12-06.log", "core.log"]);
    assert_eq!(
        fs::read_to_string(logs.join("core-2026-12-06.log")).unwrap(),
        "yesterday\n"
    );
    assert_eq!(
        fs::read_to_string(log.path()).unwrap(),
        "2026-12-07T00:00:00Z INFO today\n"
    );
}

#[test]
fn days_without_events_leave_no_file() {
    // Last written three days ago: named after that day, nothing for the days in between.
    let (_dir, log) = log_written_at("quiet\n", datetime!(2026-12-04 12:00:00 UTC));
    log.write_at(datetime!(2026-12-07 09:00:00 UTC), "INFO", "back");
    assert_eq!(
        names(log.path().parent().unwrap()),
        ["core-2026-12-04.log", "core.log"]
    );
}

#[test]
fn an_existing_dated_file_gets_the_rest_appended() {
    let (_dir, log) = log_written_at("second part\n", datetime!(2026-12-06 22:00:00 UTC));
    let logs = log.path().parent().unwrap();
    fs::write(logs.join("core-2026-12-06.log"), "first part\n").unwrap();
    log.write_at(datetime!(2026-12-07 08:00:00 UTC), "INFO", "today");
    assert_eq!(names(logs), ["core-2026-12-06.log", "core.log"]);
    assert_eq!(
        fs::read_to_string(logs.join("core-2026-12-06.log")).unwrap(),
        "first part\nsecond part\n"
    );
}

#[test]
fn keeps_thirty_days() {
    let (_dir, log) = log_written_at("yesterday\n", datetime!(2026-12-30 10:00:00 UTC));
    let logs = log.path().parent().unwrap();
    // 2026-12-02 is 29 days before 2026-12-31 and stays; 2026-12-01 is 30 days before and goes.
    for name in [
        "core-2026-11-15.log",
        "core-2026-12-01.log",
        "core-2026-12-02.log",
        "core-2026-12-20.log",
        "notes.txt",
    ] {
        fs::write(logs.join(name), "x\n").unwrap();
    }
    log.write_at(datetime!(2026-12-31 00:30:00 UTC), "INFO", "today");
    assert_eq!(
        names(logs),
        [
            "core-2026-12-02.log",
            "core-2026-12-20.log",
            "core-2026-12-30.log",
            "core.log",
            "notes.txt",
        ]
    );
}

#[test]
fn old_files_wait_for_the_next_rotation() {
    // Pruning runs only when the day changes, not on every line.
    let (_dir, log) = log_written_at("today\n", datetime!(2026-12-31 00:10:00 UTC));
    let logs = log.path().parent().unwrap();
    fs::write(logs.join("core-2026-10-01.log"), "x\n").unwrap();
    log.write_at(datetime!(2026-12-31 00:20:00 UTC), "INFO", "more");
    assert!(logs.join("core-2026-10-01.log").exists());
}
