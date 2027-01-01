use std::path::Path;
use std::time::{Duration, Instant};

use hub_agent_base::session::Variables;
use hub_schedules::scripts::{Over, ScriptAnswer, ScriptRequest, run};

#[cfg(windows)]
const SLEEPER: &[&str] = &[
    "powershell",
    "-NoProfile",
    "-NonInteractive",
    "-Command",
    "$p = Start-Process ping -ArgumentList '-n','61','127.0.0.1' -NoNewWindow -PassThru; \
     Set-Content -Encoding ascii -Path pid -Value $p.Id; Start-Sleep -Seconds 60",
];

#[cfg(unix)]
const SLEEPER: &[&str] = &["sh", "-c", "sleep 60 & echo $! > pid; sleep 60"];

const LONG_ENOUGH_TO_START_ANOTHER: u64 = 10;

fn gone_within_5s(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while hub_platform::native().is_alive(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

fn read_pid(dir: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(dir.join("pid")).ok()?;
    text.trim().parse().ok()
}

#[tokio::test]
async fn a_script_that_takes_too_long_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let request = ScriptRequest {
        id: "01A".to_string(),
        command: SLEEPER.iter().map(ToString::to_string).collect(),
        cwd: dir.path().display().to_string(),
        agent_id: "A1".to_string(),
        seconds: LONG_ENOUGH_TO_START_ANOTHER,
        ask: false,
    };
    let path = std::env::var_os("PATH");
    let answer = run(&request, &Variables::default(), path.as_deref()).await;
    let ScriptAnswer::Over(Over {
        code, timed_out, ..
    }) = answer
    else {
        panic!("{answer:?}");
    };
    assert_eq!((code, timed_out), (None, true));
    let child = read_pid(dir.path()).expect("the script had started another program");
    assert!(gone_within_5s(child), "{child} still runs");
}
