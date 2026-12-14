//! Starting and greeting `codex app-server`, against fake `codex` CLIs.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{CLIENT_NAME, ShortLived, command, handshake, spawn};
use crate::adapters::codex::Codex;
use crate::session::{AgentCtx, DriverError};
use crate::{AgentEnv, AgentKind};

/// The `result` of Codex 0.149.1's `initialize` response.
fn init_result() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex/initialize.json");
    std::fs::read_to_string(path).unwrap().trim().to_string()
}

/// A response line to the request read, without `jsonrpc` as Codex writes it.
fn reply(result: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{result}}}"#)
}

/// An error response line to the request read.
fn error_reply(code: i64, message: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"error":{{"code":{code},"message":"{message}"}}}}"#)
}

/// What Codex sends unasked right after starting.
const STATUS_CHANGED: &str = r#"{"method":"remoteControl/status/changed","params":{"status":"disabled","serverName":"host","installationId":"00000000-0000-4000-8000-000000000001","environmentId":null},"emittedAtMs":1797214200225}"#;

/// A temporary home folder and an empty `bin/` that is the whole PATH.
struct Fake {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        Fake {
            _dir: dir,
            home,
            bin,
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    /// Puts a fake `codex` in `bin/` that answers `initialize` as Codex does (a notification
    /// first), then by `replies`.
    fn codex(&self, replies: &[(&str, &[String])]) -> PathBuf {
        let mut rules = vec![(
            "\"initialize\"".to_string(),
            vec![STATUS_CHANGED.to_string(), reply(&init_result())],
        )];
        rules.extend(
            replies
                .iter()
                .map(|(on, out)| (on.to_string(), out.to_vec())),
        );
        self.codex_with(rules)
    }

    /// Puts a fake `codex` in `bin/` that answers only by `rules`.
    fn codex_with(&self, rules: Vec<(String, Vec<String>)>) -> PathBuf {
        let script = CliScript {
            replies: rules,
            ..CliScript::default()
        };
        write_recording_cli(&self.bin, Codex.executable(), &script).unwrap()
    }
}

fn ctx(env: &AgentEnv) -> AgentCtx<'_> {
    AgentCtx { env, dir: None }
}

/// The lines the fake CLI at `cli` has read so far, parsed.
fn recorded(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Waits up to 5 seconds for `pid` to be gone.
fn wait_gone(pid: u32) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    while platform.is_alive(pid) {
        assert!(Instant::now() < deadline, "pid {pid} is still alive");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[tokio::test]
async fn spawn_runs_app_server_in_the_folder() {
    let fake = Fake::new();
    let work = fake.home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("work-marker"), "").unwrap();
    let account = fake.home.join(".codex-work");
    let cli = fake.codex(&[]);
    let env = fake.env();

    let mut client = spawn(
        AgentCtx {
            env: &env,
            dir: Some(&account),
        },
        &work,
    )
    .unwrap();
    client.process().close_stdin();
    client.process().wait_exit().await;

    let recording = read_recording(&cli).unwrap();
    assert_eq!(recording.args, vec!["app-server".to_string()]);
    assert!(recording.cwd.join("work-marker").is_file());
    assert_eq!(
        recording.env.get("CODEX_HOME").map(String::as_str),
        Some(account.to_string_lossy().as_ref())
    );
}

#[test]
fn default_folder_removes_codex_home() {
    let exe = Path::new("codex");
    let cwd = Path::new("work");
    let envs = |cmd: &tokio::process::Command| -> Vec<(String, Option<String>)> {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    };
    let default = command(exe, cwd, None);
    assert_eq!(envs(&default), [("CODEX_HOME".to_string(), None)]);
    assert_eq!(
        default.as_std().get_args().collect::<Vec<_>>(),
        [OsStr::new("app-server")]
    );
    assert_eq!(default.as_std().get_current_dir(), Some(cwd));

    let dir = Path::new("other");
    let custom = command(exe, cwd, Some(dir));
    assert_eq!(
        envs(&custom),
        [("CODEX_HOME".to_string(), Some("other".to_string()))]
    );
}

#[tokio::test]
async fn no_cli_is_cli_not_found() {
    let fake = Fake::new();
    let env = fake.env();
    assert_eq!(
        spawn(ctx(&env), &fake.home).err(),
        Some(DriverError::CliNotFound)
    );
    assert_eq!(
        ShortLived::start(ctx(&env)).await.err(),
        Some(DriverError::CliNotFound)
    );
}

#[tokio::test]
async fn handshake_sends_initialize_then_initialized() {
    let fake = Fake::new();
    let cli = fake.codex(&[]);
    let env = fake.env();

    let mut client = spawn(ctx(&env), &fake.home).unwrap();
    let result = handshake(&mut client).await.unwrap();
    client.process().close_stdin();
    client.process().wait_exit().await;

    let expected: Value = serde_json::from_str(&init_result()).unwrap();
    assert_eq!(result, expected);
    assert_eq!(
        recorded(&cli),
        vec![
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "clientInfo": {"name": "alweice-hub", "version": env!("CARGO_PKG_VERSION")},
                    "capabilities": {"experimentalApi": true},
                },
            }),
            json!({"jsonrpc": "2.0", "method": "initialized", "params": null}),
        ]
    );
    assert_eq!(CLIENT_NAME, "alweice-hub");
}

#[tokio::test]
async fn handshake_errors() {
    let fake = Fake::new();
    fake.codex_with(vec![("\"initialize\"".to_string(), vec![reply("{}")])]);
    let env = fake.env();
    let mut client = spawn(ctx(&env), &fake.home).unwrap();
    assert_eq!(
        handshake(&mut client).await,
        Err(DriverError::Protocol(
            "initialize response has no userAgent".to_string()
        ))
    );

    let fake = Fake::new();
    fake.codex_with(vec![(
        "\"initialize\"".to_string(),
        vec![error_reply(-32600, "bad")],
    )]);
    let env = fake.env();
    let mut client = spawn(ctx(&env), &fake.home).unwrap();
    assert_eq!(
        handshake(&mut client).await,
        Err(DriverError::Rejected("bad".to_string()))
    );
}

#[tokio::test]
async fn short_lived_calls() {
    let fake = Fake::new();
    std::fs::write(fake.home.join("home-marker"), "").unwrap();
    let cli = fake.codex(&[(
        "\"thread/list\"",
        &[
            r#"{"method":"thread/status/changed","params":{"threadId":"t1","status":{"type":"idle"}}}"#.to_string(),
            reply(r#"{"data":[],"nextCursor":null}"#),
        ],
    )]);
    let env = fake.env();

    let mut codex = ShortLived::start(ctx(&env)).await.unwrap();
    assert_eq!(
        codex.call("thread/list", json!({})).await,
        Ok(json!({"data": [], "nextCursor": null}))
    );
    codex.end().await;
    let recording = read_recording(&cli).unwrap();
    assert!(recording.cwd.join("home-marker").is_file());

    let fake = Fake::new();
    fake.codex(&[("\"thread/list\"", &[error_reply(-32600, "nope")])]);
    let env = fake.env();
    let mut codex = ShortLived::start(ctx(&env)).await.unwrap();
    assert_eq!(
        codex.call("thread/list", json!({})).await,
        Err(DriverError::Rejected("nope".to_string()))
    );
    codex.end().await;
}

/// Puts into `bin` a `codex` that does not read stdin: it prints `boom` to stderr and exits
/// with 1 at once.
#[cfg(windows)]
fn early_exit_codex(bin: &Path) {
    // `>&2 echo boom`, not `echo boom 1>&2`: cmd prints the space before the redirection too.
    let text = "@echo off\r\n>&2 echo boom\r\nexit /b 1\r\n";
    std::fs::write(bin.join(format!("{}.cmd", Codex.executable())), text).unwrap();
}

#[cfg(unix)]
fn early_exit_codex(bin: &Path) {
    use std::io::Write;
    use std::process::Stdio;
    let text = "#!/bin/sh\necho boom >&2\nexit 1\n";
    // Written by a `sh` of its own, never opened for writing in this process: a child another
    // test thread starts meanwhile would hold it open, and running it would fail (ETXTBSY).
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(bin.join(Codex.executable()))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(text.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[tokio::test]
async fn early_exit_is_spawn() {
    let fake = Fake::new();
    early_exit_codex(&fake.bin);
    let env = fake.env();
    assert_eq!(
        ShortLived::start(ctx(&env)).await.err(),
        Some(DriverError::Spawn("exit code 1: boom".to_string()))
    );
}

#[tokio::test]
async fn end_closes_stdin() {
    let fake = Fake::new();
    let cli = fake.codex(&[]);
    let env = fake.env();

    let codex = ShortLived::start(ctx(&env)).await.unwrap();
    let started = Instant::now();
    codex.end().await;

    // The fake exits only at the end of its stdin; killing it would take the full 3 seconds.
    assert!(started.elapsed() < Duration::from_secs(3));
    wait_gone(read_recording(&cli).unwrap().pid);
}

#[tokio::test]
async fn start_in_runs_in_the_folder() {
    let fake = Fake::new();
    let probe = fake.home.join("probe");
    std::fs::create_dir_all(&probe).unwrap();
    std::fs::write(probe.join("probe-marker"), "").unwrap();
    let cli = fake.codex(&[]);
    let env = fake.env();

    let codex = ShortLived::start_in(ctx(&env), &probe).await.unwrap();
    codex.end().await;

    assert!(
        read_recording(&cli)
            .unwrap()
            .cwd
            .join("probe-marker")
            .is_file()
    );
}
