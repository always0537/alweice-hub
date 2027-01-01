use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hub_agent_base::session::Variables;
use hub_base::paths::PathRules;
use hub_base::store::open_partial;
use hub_base::testing::{App, JSON, Resp, assert_error, part_env};
use hub_base::{BaseHooks, Db};
use hub_machines::machines::Route;
use hub_machines::testing::remote::{Answer, FakeRemote, serve};
use hub_machines::testing::rig::route_to;
use hub_platform::{HostOs, find_executable, host_os};
use serde_json::{Value, json};

use super::end::{End, KEPT};
use super::*;
use crate::rig::{Rig, row, sign_in};
use crate::testing::migrations;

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
    assert!(told.stdout.contains("done"), "{}", told.stdout);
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

fn not_here() -> Result<ScriptAnswer, ActError> {
    let message = "This script is not running here.";
    Err(ActError::refused("SCRIPT_NOT_FOUND", message))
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
        let answer = rig.schedules.scripts().ask(LOCAL, request).await.unwrap();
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
        tokio::spawn(async move { scripts.ask(LOCAL, request).await })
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
    assert_eq!(asking.await.unwrap(), not_here());
    let late = ScriptRequest {
        id: "01B".to_string(),
        ..request
    };
    assert_eq!(scripts.ask(LOCAL, late).await, not_here());
}

struct Machine {
    _dir: tempfile::TempDir,
    env: PartEnv,
    machines: MachinesState,
    takes: Arc<Takes>,
    scripts: Scripts,
    app: App,
}

impl Machine {
    async fn start() -> Machine {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_partial(dir.path(), &migrations()).unwrap();
        let (env, _) = part_env(dir.path(), None, Db::new(conn), BaseHooks::default());
        let rules = PathRules::new([hub_machines::rules(), crate::rules()].concat());
        let deps = hub_machines::Deps {
            rules: rules.clone(),
            ..hub_machines::Deps::for_test(&env)
        };
        let part = hub_machines::assemble(&env, deps, Default::default());
        let part = part.await.unwrap();
        let takes = Arc::new(Takes::default());
        let runner = takes.clone();
        let scripts = Scripts::run_by(runner, Arc::default(), &part.state, &Hooks::default());
        let routes = part.router.merge(api::routes().with_state(scripts.clone()));
        Machine {
            _dir: dir,
            app: App::new(routes, &env.auth, rules, None),
            env,
            machines: part.state,
            takes,
            scripts,
        }
    }

    async fn connect(&self, there: &FakeRemote, features: &[&str]) {
        let machines = &self.machines.machines;
        let route = route_to(there.port, &there.token);
        let there = row("m1", "box");
        machines.connect_with_for_test(there, route, features).await;
    }

    async fn post(&self, body: &Value) -> Resp {
        let bearer = self.app.bearer();
        let headers = [("Authorization", bearer.as_str()), JSON];
        let body = body.to_string();
        self.app.req("POST", PATH, &headers, body).await
    }
}

fn posted() -> Value {
    json!({"id": "01KDVJ5A3M6Q1W0Z8X7C9V2B4N", "command": ["uv", "run"], "cwd": "/srv",
           "agentId": "A1", "seconds": 300})
}

#[tokio::test]
async fn another_hub_runs_a_script_with_the_token() {
    let here = Machine::start().await;
    sign_in(&here.env, &here.app).await;
    let mut asked = posted();
    asked["ask"] = json!(true);
    let unknown = here.post(&asked).await;
    let message = "This script is not running here.";
    assert_error(&unknown, 404, "SCRIPT_NOT_FOUND", message);

    let told = here.post(&posted()).await;
    assert_eq!((told.status, told.json()), (200, json!(done())));
    assert_eq!(here.post(&asked).await.json(), json!(done()));
    assert_eq!(here.takes.count(), 1);
}

#[tokio::test]
async fn a_browser_cannot_run_a_script() {
    let here = Machine::start().await;
    let cookie = sign_in(&here.env, &here.app).await;
    let body = posted().to_string();
    let signed_out = here.app.req("POST", PATH, &[JSON], body).await;
    assert_error(&signed_out, 401, "UNAUTHORIZED", "Sign in first.");
    let signed_in = here.app.as_browser("POST", PATH, &cookie).await;
    let message = "This action is only available from the command line.";
    assert_error(&signed_in, 403, "TOKEN_REQUIRED", message);
    here.app.as_browser("POST", "/api/lock", &cookie).await;
    let locked = here.app.as_browser("POST", PATH, &cookie).await;
    assert_error(&locked, 423, "LOCKED", "The Hub is locked.");
    assert_eq!(here.takes.count(), 0);
}

#[tokio::test]
async fn a_browser_cannot_run_a_script_on_another_machine() {
    let here = Machine::start().await;
    let cookie = sign_in(&here.env, &here.app).await;
    let there = serve(|_, _| Answer::json(200, "{}")).await;
    here.connect(&there, hub_machines::hub::FEATURES).await;
    let path = format!("/api/machines/m1{PATH}");
    let refused = here.app.as_browser("POST", &path, &cookie).await;
    assert_eq!((refused.status, &*refused.code()), (404, "NOT_FORWARDED"));
    let passed_on = "/api/machines/m1/api/sessions";
    let passed_on = here.app.as_browser("GET", passed_on, &cookie).await;
    assert_eq!(passed_on.status, 200, "{}", passed_on.body);
    assert!(!there.seen_at("/api/sessions").is_empty());
    assert!(there.seen_at(PATH).is_empty());
    assert_eq!(here.takes.count(), 0);
}

#[tokio::test]
async fn a_wrong_request_runs_nothing() {
    let here = Machine::start().await;
    sign_in(&here.env, &here.app).await;
    let of_strings = "\"command\" must be a list of strings with at least one.";
    let of_seconds = "\"seconds\" must be a whole number of at least 1.";
    for (field, wrong, message) in [
        ("id", json!("01A"), "\"id\" must be a ULID."),
        ("command", json!([]), of_strings),
        ("command", json!(["uv", 1]), of_strings),
        ("command", json!("uv run"), of_strings),
        ("cwd", json!(null), "\"cwd\" must be a string."),
        ("agentId", json!(1), "\"agentId\" must be a string."),
        ("seconds", json!(0), of_seconds),
        ("seconds", json!(-5), of_seconds),
        ("seconds", json!(1.5), of_seconds),
        ("ask", json!("yes"), "\"ask\" must be true or false."),
    ] {
        let mut body = posted();
        body[field] = wrong;
        assert_error(&here.post(&body).await, 400, "BAD_REQUEST", message);
    }
    assert_eq!(here.takes.count(), 0);
}

#[tokio::test]
async fn a_script_runs_here_or_on_the_machine_it_is_for() {
    let here = Machine::start().await;
    let there = serve(|_, before| match before {
        0 => Answer::json(200, &json!(done()).to_string()),
        1 => {
            let message = "This script is not running here.";
            let error = json!({"code": "SCRIPT_NOT_FOUND", "message": message});
            Answer::json(404, &json!({ "error": error }).to_string())
        }
        _ => Answer::json(200, "{}"),
    })
    .await;
    here.connect(&there, &[SCHEDULES]).await;
    assert_eq!(here.scripts.ask(LOCAL, first()).await, Ok(done()));
    assert_eq!(here.takes.count(), 1);
    assert!(there.seen_at(PATH).is_empty());

    assert_eq!(here.scripts.ask("m1", first()).await, Ok(done()));
    assert_eq!(here.scripts.ask("m1", again()).await, not_here());
    let odd = here.scripts.ask("m1", again()).await;
    assert_eq!(odd, Err(ActError::Unknown));
    assert_eq!(here.takes.count(), 1);
    let seen = there.seen_at(PATH);
    let sent: Value = serde_json::from_str(&seen[0].body).unwrap();
    let expected = json!({"id": "01A", "command": ["poll"], "cwd": "/srv", "agentId": "A1",
                          "seconds": 60, "ask": false});
    assert_eq!((&*seen[0].method, sent), ("POST", expected));
}

#[tokio::test]
async fn a_machine_that_cannot_run_a_script_says_why() {
    let here = Machine::start().await;
    let there = serve(|_, _| Answer::cut_off()).await;
    here.connect(&there, &[SCHEDULES]).await;
    let cut_off = here.scripts.ask("m1", first()).await;
    assert_eq!(cut_off, Err(ActError::Unknown));

    here.connect(&there, &["session-teams"]).await;
    let before = there.seen_at(PATH).len();
    let too_old = ActError::refused("UPDATE_NEEDED", "Update Alweice Hub on box first.");
    assert_eq!(here.scripts.ask("m1", first()).await, Err(too_old));
    assert_eq!(there.seen_at(PATH).len(), before);

    let machines = &here.machines.machines;
    let asleep = row("m2", "laptop");
    machines.connect_for_test(asleep, Route::Offline).await;
    let offline = ActError::Offline {
        machine: "laptop".to_string(),
    };
    assert_eq!(here.scripts.ask("m2", first()).await, Err(offline));
    assert_eq!(here.takes.count(), 0);
}
