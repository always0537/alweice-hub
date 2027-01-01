use std::ffi::OsString;
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use hub_platform::script::{Ended, Leftovers, NotStarted, Script, run_script};
use hub_platform::{HostOs, host_os};

const LONG_ENOUGH_TO_START_ANOTHER: Duration = Duration::from_secs(10);
const A_MINUTE: Duration = Duration::from_secs(60);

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
    let helper = ["helper_left_behind", "--exact", "--nocapture"];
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

fn run<'a>(
    command: &'a [String],
    cwd: &'a Path,
    limit: Duration,
    path: &'a OsString,
) -> impl Future<Output = Result<Ended, NotStarted>> + 'a {
    let leftovers = Leftovers::Keep;
    let script = Script {
        command,
        cwd,
        limit,
        leftovers,
    };
    run_script(script, Some(path), |cmd| {
        cmd.env(HELPER_ENV, "left");
    })
}

fn path() -> OsString {
    std::env::var_os("PATH").unwrap()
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
        !hub_platform::native().is_alive(pid)
    })
    .await;
}

#[tokio::test]
async fn what_a_successful_script_leaves_can_still_print() {
    let dir = tempfile::tempdir().unwrap();
    let command = leaves_the_helper();
    let ended = run(&command, dir.path(), A_MINUTE, &path()).await.unwrap();
    std::fs::write(dir.path().join("go"), "").unwrap();
    assert_eq!((ended.code, ended.timed_out), (Some(0), false));
    let printed = dir.path().join("printed");
    until("what was left could not print", || printed.exists()).await;
}

#[tokio::test]
async fn a_script_that_takes_too_long_is_gone_with_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("Start-Sleep -Seconds 60", "sleep 60");
    let limit = LONG_ENOUGH_TO_START_ANOTHER;
    let ended = run(&command, dir.path(), limit, &path()).await.unwrap();
    assert_eq!((ended.code, ended.timed_out), (None, true));
    the_other_is_gone(dir.path()).await;
}

#[tokio::test]
async fn a_script_that_fails_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("exit 3", "exit 3");
    let ended = run(&command, dir.path(), A_MINUTE, &path()).await.unwrap();
    assert_eq!((ended.code, ended.timed_out), (Some(3), false));
    the_other_is_gone(dir.path()).await;
}

#[tokio::test]
async fn a_script_nobody_waits_for_any_more_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("Start-Sleep -Seconds 60", "sleep 60");
    let (pid, path) = (dir.path().join("pid"), path());
    tokio::select! {
        ended = run(&command, dir.path(), A_MINUTE, &path) => panic!("{ended:?}"),
        () = until("the script never started", || pid.exists()) => {}
    }
    the_other_is_gone(dir.path()).await;
}
