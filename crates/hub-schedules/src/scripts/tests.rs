use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hub_agent_base::session::Variables;
use hub_platform::{HostOs, find_executable, host_os};
use serde_json::json;

use super::end::{End, KEPT};
use super::kept::{NotHere, Runner};
use super::*;
use crate::rig::Rig;

fn of(command: Vec<String>, cwd: &Path) -> ScriptRequest {
    ScriptRequest {
        id: "01A".to_string(),
        command,
        cwd: cwd.to_string_lossy().into_owned(),
        agent_id: "A1".to_string(),
        seconds: 60,
        ask: false,
    }
}

fn shell() -> &'static str {
    match host_os() {
        HostOs::Windows => "powershell",
        HostOs::Linux => "sh",
    }
}

fn shell_path() -> PathBuf {
    find_executable(shell(), std::env::var_os("PATH").as_deref()).unwrap()
}

fn in_shell(windows: &str, linux: &str) -> Vec<String> {
    let command = match host_os() {
        HostOs::Windows => vec![
            shell(),
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            windows,
        ],
        HostOs::Linux => vec![shell(), "-c", linux],
    };
    command.into_iter().map(str::to_string).collect()
}

fn starts_another_and(windows: &str, linux: &str) -> Vec<String> {
    in_shell(
        &format!(
            "$p = Start-Process ping -ArgumentList '-n','61','127.0.0.1' -NoNewWindow -PassThru; \
             Set-Content -Encoding ascii -Path pid -Value $p.Id; {windows}"
        ),
        &format!("sleep 60 & echo $! > pid; {linux}"),
    )
}

async fn run_here(request: &ScriptRequest) -> ScriptAnswer {
    let path = std::env::var_os("PATH");
    run(request, &Variables::default(), path.as_deref()).await
}

fn over(answer: ScriptAnswer) -> Over {
    match answer {
        ScriptAnswer::Over(over) => over,
        other => panic!("{other:?}"),
    }
}

fn not_started(answer: ScriptAnswer) -> (NotStartedCode, String) {
    match answer {
        ScriptAnswer::NotStarted(NotStarted { code, why }) => (code, why),
        other => panic!("{other:?}"),
    }
}

async fn gone_within_5s(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while hub_platform::native().is_alive(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    true
}

fn read_pid(dir: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(dir.join("pid")).ok()?;
    text.trim().parse().ok()
}

#[tokio::test]
async fn what_a_script_prints_and_its_code_are_told() {
    let dir = tempfile::tempdir().unwrap();
    for code in [0, 3] {
        let command = in_shell(
            &format!("'news'; [Console]::Error.WriteLine('oops'); exit {code}"),
            &format!("echo news; echo oops >&2; exit {code}"),
        );
        let told = over(run_here(&of(command, dir.path())).await);
        assert_eq!((told.code, told.timed_out), (Some(code), false));
        assert_eq!((told.stdout.trim(), told.stderr.trim()), ("news", "oops"));
    }
}

#[tokio::test]
async fn a_script_runs_in_its_folder_with_the_variables_and_nothing_to_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mark"), "here").unwrap();
    let command = in_shell(
        "Get-Content mark; $env:OF_THE_AGENT; $env:CARGO_PKG_NAME; \
         \"<$([Console]::In.ReadToEnd())>\"",
        "cat mark; echo; echo $OF_THE_AGENT; echo $CARGO_PKG_NAME; echo \"<$(cat)>\"",
    );
    let of_the_agent = ("OF_THE_AGENT".to_string(), "its own".to_string());
    let variables = Variables([of_the_agent].into());
    let path = std::env::var_os("PATH");
    let told = run(&of(command, dir.path()), &variables, path.as_deref()).await;
    let lines: Vec<String> = over(told).stdout.lines().map(str::to_string).collect();
    assert_eq!(lines, ["here", "its own", "hub-schedules", "<>"]);
}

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

#[tokio::test]
async fn a_folder_that_is_not_there_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    for cwd in [dir.path().join("gone"), file] {
        let answer = run_here(&of(vec![shell().to_string()], &cwd)).await;
        let why = format!("{} doesn't exist or isn't a folder.", cwd.display());
        assert_eq!(not_started(answer), (NotStartedCode::CwdNotFound, why));
    }
}

#[tokio::test]
async fn a_program_that_is_not_there_is_told_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone.exe").display().to_string();
    for name in ["no-such-program", &gone] {
        let answer = run_here(&of(vec![name.to_string()], dir.path())).await;
        let why = format!(
            "There is no program named \"{name}\". On Windows, give its full path, or its name \
             without \".exe\"."
        );
        assert_eq!(not_started(answer), (NotStartedCode::CommandNotFound, why));
    }
}

#[tokio::test]
async fn a_program_can_be_given_by_its_full_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut command = in_shell("'news'", "echo news");
    command[0] = shell_path().display().to_string();
    let told = over(run_here(&of(command, dir.path())).await);
    assert_eq!((told.code, told.stdout.trim()), (Some(0), "news"));
}

#[tokio::test]
async fn what_the_system_says_of_a_file_it_cannot_run_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "no program").unwrap();
    let command = vec![notes.display().to_string()];
    let (code, why) = not_started(run_here(&of(command, dir.path())).await);
    assert_eq!(code, NotStartedCode::Other);
    assert!(why.contains("os error"), "{why}");
}

#[tokio::test]
async fn what_a_script_leaves_behind_ends_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("'done'", "echo done");
    let begun = Instant::now();
    let told = over(run_here(&of(command, dir.path())).await);
    assert!(begun.elapsed() < Duration::from_secs(40));
    assert_eq!((told.code, told.timed_out), (Some(0), false));
    assert_eq!(told.stdout.lines().last(), Some("done"));
    let left = read_pid(dir.path()).unwrap();
    assert!(gone_within_5s(left).await, "{left} still runs");
}

#[test]
fn answers_are_told_in_json() {
    let over = Over {
        code: None,
        stdout: "a".to_string(),
        stderr: String::new(),
        timed_out: true,
    };
    let not_started = NotStarted {
        code: NotStartedCode::CwdNotFound,
        why: "gone".to_string(),
    };
    let told = json!([
        {"state": "running"},
        {"state": "over", "code": null, "stdout": "a", "stderr": "", "timedOut": true},
        {"state": "not_started", "code": "CWD_NOT_FOUND", "why": "gone"},
    ]);
    let answers = [
        ScriptAnswer::Running,
        ScriptAnswer::Over(over),
        ScriptAnswer::NotStarted(not_started),
    ];
    assert_eq!(json!(answers), told);
    assert_eq!(
        serde_json::from_value::<Vec<ScriptAnswer>>(told).unwrap(),
        answers
    );
}

const MINUTE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Takes {
    time: Duration,
    runs: AtomicUsize,
}

fn done() -> ScriptAnswer {
    ScriptAnswer::Over(Over {
        code: Some(0),
        stdout: "news".to_string(),
        stderr: String::new(),
        timed_out: false,
    })
}

#[async_trait]
impl Runner for Takes {
    async fn run(&self, _request: &ScriptRequest) -> ScriptAnswer {
        self.runs.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.time).await;
        done()
    }
}

fn taking(time: Duration, hooks: &Hooks) -> (Arc<Takes>, KeptRuns) {
    let takes = Arc::new(Takes {
        time,
        ..Takes::default()
    });
    (takes.clone(), KeptRuns::new(takes, hooks.script_wait()))
}

impl Takes {
    fn count(&self) -> usize {
        self.runs.load(Ordering::SeqCst)
    }
}

fn first() -> ScriptRequest {
    of(vec!["poll".to_string()], Path::new("/srv"))
}

fn again() -> ScriptRequest {
    ScriptRequest {
        ask: true,
        ..first()
    }
}

#[tokio::test(start_paused = true)]
async fn a_long_script_runs_on_and_is_asked_about_again() {
    let hooks = Hooks {
        script_wait: Some(Duration::from_secs(1)),
        ..Hooks::default()
    };
    let (takes, runs) = taking(Duration::from_millis(1500), &hooks);
    assert_eq!(runs.ask(first()).await, Ok(ScriptAnswer::Running));
    assert_eq!(runs.ask(again()).await, Ok(done()));
    assert_eq!(runs.ask(first()).await, Ok(done()));
    assert_eq!(takes.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_script_runs_on_when_nobody_waits_for_it() {
    let (takes, runs) = taking(Duration::from_secs(5), &Hooks::default());
    let left = tokio::time::timeout(Duration::from_secs(1), runs.ask(first())).await;
    assert!(left.is_err());
    assert_eq!(runs.ask(again()).await, Ok(done()));
    assert_eq!(takes.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_script_asked_for_twice_at_once_runs_once() {
    let (takes, runs) = taking(Duration::from_secs(1), &Hooks::default());
    let both = tokio::join!(runs.ask(first()), runs.ask(first()));
    assert_eq!(both, (Ok(done()), Ok(done())));
    assert_eq!(takes.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn what_became_of_a_script_is_kept_for_ten_minutes_after_its_end() {
    let (takes, runs) = taking(11 * MINUTE, &Hooks::default());
    let begun = tokio::time::Instant::now();
    assert_eq!(runs.ask(first()).await, Ok(ScriptAnswer::Running));
    assert_eq!(begun.elapsed(), Duration::from_secs(20));
    let end = begun + 11 * MINUTE;
    for after in [1, 9] {
        tokio::time::sleep_until(end + after * MINUTE).await;
        assert_eq!(runs.ask(again()).await, Ok(done()), "{after} minutes");
    }
    tokio::time::sleep_until(end + 11 * MINUTE).await;
    assert_eq!(runs.ask(again()).await, Err(NotHere));
    assert_eq!(takes.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn asking_about_a_script_nobody_started_starts_nothing() {
    let (takes, runs) = taking(Duration::ZERO, &Hooks::default());
    assert_eq!(runs.ask(again()).await, Err(NotHere));
    assert_eq!(runs.ask(first()).await, Ok(done()));
    assert_eq!(takes.count(), 1);
}

struct Given(Result<Variables, String>);

#[async_trait]
impl AgentVariables for Given {
    async fn of(&self, _agent: &str) -> Result<Variables, String> {
        self.0.clone()
    }
}

#[tokio::test]
async fn a_script_does_not_run_without_the_variables_of_its_agent() {
    for why in ["The Hub is still starting.", "no such table"] {
        let rig = Rig::start().await;
        if why == "no such table" {
            let unread = Given(Err(why.to_string()));
            rig.schedules.scripts().set_variables(Arc::new(unread));
        }
        let dir = tempfile::tempdir().unwrap();
        let request = of(in_shell("'news'", "echo news"), dir.path());
        let answer = rig.schedules.scripts().0.runs.ask(request).await.unwrap();
        let other = (NotStartedCode::Other, why.to_string());
        assert_eq!(not_started(answer), other);
    }
}

#[tokio::test]
async fn a_script_ends_when_the_hub_stops() {
    let rig = Rig::start().await;
    let scripts = rig.schedules.scripts().clone();
    scripts.set_variables(Arc::new(Given(Ok(Variables::default()))));
    let dir = tempfile::tempdir().unwrap();
    let command = starts_another_and("Start-Sleep -Seconds 60", "sleep 60");
    let request = of(command, dir.path());
    let asking = {
        let (scripts, request) = (scripts.clone(), request.clone());
        tokio::spawn(async move { scripts.0.runs.ask(request).await })
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let other = loop {
        if let Some(pid) = read_pid(dir.path()) {
            break pid;
        }
        assert!(Instant::now() < deadline, "the script never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let begun = Instant::now();
    (rig.stop)().await;
    assert!(begun.elapsed() < Duration::from_secs(2));
    assert!(gone_within_5s(other).await, "{other} still runs");
    assert_eq!(asking.await.unwrap(), Err(NotHere));
    let late = ScriptRequest {
        id: "01B".to_string(),
        ..request
    };
    assert_eq!(scripts.0.runs.ask(late).await, Err(NotHere));
}
