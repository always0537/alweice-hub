use std::ffi::OsString;
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use hub_platform::script::{Ended, Leftovers, NotStarted, Script, run_script};
use hub_platform::{HostOs, host_os};

const A_MINUTE: Duration = Duration::from_secs(60);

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
