//! The Codex account e-mail: the result of `account/read`, and asking a fake `codex` for it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::session::AgentCtx;
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::email_of;
use crate::adapters::codex::Codex;

/// The `result` of Codex 0.149.1's `initialize` response.
const INIT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/codex/initialize.json"
));

const CHATGPT: &str = r#"{"account":{"type":"chatgpt","email":" someone@example.com ","planType":"plus"},"requiresOpenaiAuth":true}"#;

/// A response line to the request read, without `jsonrpc` as Codex writes it.
fn reply(result: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{}}}"#, result.trim())
}

fn error_reply(message: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"error":{{"code":-32600,"message":"{message}"}}}}"#)
}

fn init_rule() -> (String, Vec<String>) {
    ("\"initialize\"".to_string(), vec![reply(INIT)])
}

fn account_rule(line: String) -> (String, Vec<String>) {
    ("\"account/read\"".to_string(), vec![line])
}

/// A temporary home folder and an empty `bin/` that is the whole PATH.
struct Fake {
    dir: TempDir,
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
        Fake { dir, home, bin }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    /// Puts a fake `codex` in `bin/` that answers only by `rules`.
    fn codex(&self, rules: Vec<(String, Vec<String>)>) -> PathBuf {
        let script = CliScript {
            replies: rules,
            ..CliScript::default()
        };
        write_recording_cli(&self.bin, Codex.executable(), &script).unwrap()
    }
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

/// The lines the fake CLI at `cli` read, parsed.
fn recorded(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn email_of_the_result() {
    assert_eq!(
        email_of(&serde_json::from_str(CHATGPT).unwrap()),
        Some("someone@example.com".to_string())
    );

    for email in [json!(null), json!(42), json!("not-an-email"), json!("")] {
        let result = json!({"account": {"type": "chatgpt", "email": email, "planType": "plus"}});
        assert_eq!(email_of(&result), None, "{result}");
    }

    for result in [
        json!({"account": {"type": "apiKey"}, "requiresOpenaiAuth": true}),
        json!({
            "account": {"type": "amazonBedrock", "usesCodexManagedCredentials": false},
            "requiresOpenaiAuth": false,
        }),
        json!({"account": null, "requiresOpenaiAuth": true}),
        json!({"requiresOpenaiAuth": false}),
        json!({"account": {"email": "someone@example.com"}}),
        json!({}),
    ] {
        assert_eq!(email_of(&result), None, "{result}");
    }
}

#[tokio::test]
async fn reads_the_chatgpt_account() {
    let fake = Fake::new();
    let cli = fake.codex(vec![init_rule(), account_rule(reply(CHATGPT))]);
    let env = fake.env();

    let email = Codex
        .account_email(AgentCtx {
            env: &env,
            dir: None,
        })
        .await;

    assert_eq!(email.as_deref(), Some("someone@example.com"));
    let reads: Vec<Value> = recorded(&cli)
        .into_iter()
        .filter(|line| line["method"] == "account/read")
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(reads[0]["params"], json!({"refreshToken": false}));
    wait_gone(read_recording(&cli).unwrap().pid);
}

#[tokio::test]
async fn uses_the_account_folder() {
    let fake = Fake::new();
    let work_dir = fake.dir.path().join(".codex-work");
    std::fs::create_dir_all(&work_dir).unwrap();
    let cli = fake.codex(vec![init_rule(), account_rule(reply(CHATGPT))]);
    let env = fake.env();

    let email = Codex
        .account_email(AgentCtx {
            env: &env,
            dir: Some(&work_dir),
        })
        .await;

    assert_eq!(email.as_deref(), Some("someone@example.com"));
    assert_eq!(
        read_recording(&cli)
            .unwrap()
            .env
            .get("CODEX_HOME")
            .map(String::as_str),
        Some(work_dir.to_string_lossy().as_ref())
    );
}

#[tokio::test]
async fn other_answers_are_none() {
    for line in [
        reply(r#"{"account":{"type":"apiKey"},"requiresOpenaiAuth":true}"#),
        error_reply("nope"),
    ] {
        let fake = Fake::new();
        fake.codex(vec![init_rule(), account_rule(line.clone())]);
        let env = fake.env();
        let email = Codex
            .account_email(AgentCtx {
                env: &env,
                dir: None,
            })
            .await;
        assert_eq!(email, None, "{line}");
    }
}

#[tokio::test]
async fn no_codex_is_none() {
    let fake = Fake::new();
    let env = fake.env();
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    assert_eq!(Codex.account_email(ctx).await, None);

    let fake = Fake::new();
    fake.codex(vec![(
        "\"initialize\"".to_string(),
        vec![error_reply("bad")],
    )]);
    let env = fake.env();
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    assert_eq!(Codex.account_email(ctx).await, None);
}

#[tokio::test]
async fn dropping_it_ends_codex() {
    let fake = Fake::new();
    // `account/read` is never answered.
    let cli = fake.codex(vec![init_rule()]);
    let env = fake.env();
    let mut email = Box::pin(Codex.account_email(AgentCtx {
        env: &env,
        dir: None,
    }));

    // Driven until `account/read` is sent; PowerShell may take a while to start the fake.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let polled = tokio::time::timeout(Duration::from_millis(50), &mut email).await;
        assert!(polled.is_err(), "account_email returned: {polled:?}");
        if read_recording(&cli).is_ok_and(|r| r.stdin.iter().any(|l| l.contains("account/read"))) {
            break;
        }
        assert!(Instant::now() < deadline, "account/read was never sent");
    }
    let pid = read_recording(&cli).unwrap().pid;
    drop(email);

    wait_gone(pid);
}
