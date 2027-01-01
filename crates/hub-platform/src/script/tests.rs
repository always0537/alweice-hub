use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::process::Command;

use super::end::{End, KEPT};
use super::{Ended, Leftovers, NotStarted, Script, find_program, run_script};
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

#[cfg(windows)]
fn starts_another_and(windows: &str, _linux: &str) -> Vec<String> {
    let script = format!(
        "$p = Start-Process ping -ArgumentList '-n','61','127.0.0.1' -NoNewWindow -PassThru; \
         Set-Content -Encoding ascii -Path new -Value $p.Id; Rename-Item new pid; {windows}"
    );
    let shell = ["powershell", "-NoProfile", "-NonInteractive", "-Command"];
    let command = shell.into_iter().chain([script.as_str()]);
    command.map(str::to_string).collect()
}

#[cfg(unix)]
fn starts_another_and(_windows: &str, linux: &str) -> Vec<String> {
    let script = format!("sleep 60 & echo $! > new; mv new pid; {linux}");
    ["sh", "-c", &script].map(str::to_string).to_vec()
}

const HELPER_ENV: &str = "HUB_TEST_HELPER";

fn leaves_the_helper() -> Vec<String> {
    let this = std::env::current_exe().unwrap().display().to_string();
    let helper = [
        "script::tests::helper_left_behind",
        "--exact",
        "--nocapture",
    ];
    let command: Vec<&str> = match host_os() {
        HostOs::Windows => [&["cmd", "/d", "/c", "start", "/b", &this][..], &helper].concat(),
        HostOs::Linux => [&["sh", "-c", "\"$@\" &", "sh", &this][..], &helper].concat(),
    };
    command.into_iter().map(str::to_string).collect()
}

#[test]
fn helper_left_behind() {
    if std::env::var(HELPER_ENV).as_deref() != Ok("left") {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while !Path::new("go").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    for _ in 0..5 {
        if writeln!(std::io::stdout(), "later").is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::fs::write("printed", "").unwrap();
}

async fn run(command: &[String], cwd: &Path) -> Ended {
    let script = Script {
        command,
        cwd,
        limit: TWO_MINUTES,
        leftovers: Leftovers::Keep,
    };
    let path = std::env::var_os("PATH");
    let as_helper = |cmd: &mut Command| {
        cmd.env(HELPER_ENV, "left");
    };
    let ended = run_script(script, path.as_deref(), as_helper).await;
    ended.unwrap()
}

async fn until(what: &str, is_so: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !is_so() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn the_other_is_gone(dir: &Path) {
    let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
    let pid: u32 = pid.trim().parse().unwrap();
    until("the other program still runs", || {
        !crate::native().is_alive(pid)
    })
    .await;
}

#[tokio::test]
async fn a_script_that_takes_too_long_is_gone_with_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("Start-Sleep -Seconds 60", "sleep 60");
    let pid = dir.path().join("pid");
    let time_passes = async {
        until("the script never started", || pid.exists()).await;
        tokio::time::pause();
        tokio::time::advance(TWO_MINUTES).await;
        tokio::time::resume();
    };
    let (ended, ()) = tokio::join!(run(&command, dir.path()), time_passes);
    assert_eq!((ended.code, ended.timed_out), (None, true));
    the_other_is_gone(dir.path()).await;
}

#[tokio::test]
async fn a_script_that_fails_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("exit 3", "exit 3");
    let ended = run(&command, dir.path()).await;
    assert_eq!((ended.code, ended.timed_out), (Some(3), false));
    the_other_is_gone(dir.path()).await;
}

#[tokio::test]
async fn a_script_nobody_waits_for_any_more_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("Start-Sleep -Seconds 60", "sleep 60");
    let pid = dir.path().join("pid");
    tokio::select! {
        ended = run(&command, dir.path()) => panic!("{ended:?}"),
        () = until("the script never started", || pid.exists()) => {}
    }
    the_other_is_gone(dir.path()).await;
}

#[tokio::test]
async fn what_a_successful_script_leaves_can_still_print() {
    let dir = tempfile::tempdir().unwrap();
    let ended = run(&leaves_the_helper(), dir.path()).await;
    std::fs::write(dir.path().join("go"), "").unwrap();
    assert_eq!((ended.code, ended.timed_out), (Some(0), false));
    let printed = dir.path().join("printed");
    until("what was left could not print", || printed.exists()).await;
}
