use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use super::end::{End, KEPT};
use super::{Ended, NotStarted, find_program};
use crate::{HostOs, host_os};

fn end_of(parts: &[&[u8]]) -> String {
    let mut end = End::default();
    for part in parts {
        end.add(part);
    }
    end.into_text()
}

#[test]
fn only_the_end_of_a_long_output_is_kept() {
    let long = "a".repeat(KEPT);
    assert_eq!(end_of(&[long.as_bytes()]), long);
    assert_eq!(
        end_of(&[b"first", long.as_bytes(), b"last"]),
        format!("{}last", "a".repeat(KEPT - 4))
    );
}

#[test]
fn a_kept_end_begins_with_a_whole_character() {
    for (cut, text) in [(1, "é"), (2, "字"), (3, "😀")] {
        let rest = "a".repeat(KEPT - cut);
        assert_eq!(end_of(&[text.as_bytes(), rest.as_bytes()]), rest, "{text}");
    }
    let whole = format!("字{}", "a".repeat(KEPT - 3));
    assert_eq!(end_of(&[b"before", whole.as_bytes()]), whole);
}

#[test]
fn bytes_that_are_no_text_are_shown_as_such() {
    assert_eq!(end_of(&[b"a\xFFb"]), "a\u{FFFD}b");
    assert_eq!(end_of(&[b"\x80b"]), "\u{FFFD}b");
}

const TWO_MINUTES: Duration = Duration::from_secs(120);

fn ended(code: Option<i32>, stdout: &str, stderr: &str) -> Ended {
    Ended {
        timed_out: false,
        code,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    }
}

#[test]
fn a_script_that_failed_says_why() {
    let late = Ended {
        timed_out: true,
        ..ended(None, "some", "half way")
    };
    for (ended, why) in [
        (ended(Some(0), "done", "a warning"), None),
        (
            ended(Some(3), "out", "first\n no such host \r\n\n"),
            Some("no such host"),
        ),
        (
            ended(Some(3), "FAIL: no menu\n\n", " \n"),
            Some("FAIL: no menu"),
        ),
        (ended(Some(3), "", ""), Some("It ended with code 3.")),
        (ended(None, "", ""), Some("It ended without a code.")),
        (late, Some("It ran longer than 2 minutes.")),
    ] {
        assert_eq!(ended.failure(TWO_MINUTES).as_deref(), why);
    }
}

fn path_to(dir: &Path) -> OsString {
    std::env::join_paths([dir]).unwrap()
}

#[test]
fn a_program_that_can_be_started_is_found_by_name_and_by_path() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(match host_os() {
        HostOs::Windows => "vpn.cmd",
        HostOs::Linux => "vpn",
    });
    std::fs::write(&file, "").unwrap();
    crate::make_executable(&file).unwrap();
    let path = path_to(dir.path());
    for name in ["vpn", file.to_str().unwrap()] {
        assert_eq!(find_program(name, Some(&path)).as_ref(), Ok(&file));
    }
}

#[test]
fn a_program_that_is_not_there_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone.exe").display().to_string();
    for name in ["no-such-program", &gone] {
        let why = format!(
            "There is no program named \"{name}\". On Windows, give its full path, or its name \
             without \".exe\"."
        );
        let found = find_program(name, Some(&path_to(dir.path())));
        assert_eq!(found, Err(NotStarted::NoProgram(why)));
    }
}

#[test]
fn a_file_that_cannot_be_started_by_itself_names_what_starts_it() {
    let dir = tempfile::tempdir().unwrap();
    let (name, starter) = match host_os() {
        HostOs::Windows => ("vpn.ps1", "powershell -File"),
        HostOs::Linux => ("vpn.sh", "sh"),
    };
    let file = dir.path().join(name).display().to_string();
    std::fs::write(&file, "").unwrap();
    let why = format!(
        "{file} can't be started by itself. Start it with its program, for example: {starter} {file}"
    );
    assert_eq!(find_program(&file, None), Err(NotStarted::NoProgram(why)));
}
