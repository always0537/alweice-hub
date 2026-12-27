//! Signing in to Codex, against a fake `codex app-server` that answers as 0.149.1 does. The
//! notification of a sign-in that worked is written from Codex's schema, not recorded.

use std::path::Path;
use std::time::Duration;

use hub_agent_base::adapters::sign_in::testing::{
    Fake, Running, check_dropping, check_folders, is_alive,
};
use hub_agent_base::adapters::testing::assert_gone;
use hub_agent_base::session::AgentCtx;
use hub_agent_base::sign_in::{SignInError, SignInStep};
use hub_platform::testing::{CliScript, read_recording};
use serde_json::{Value, json};

use super::sign_in_within;
use crate::adapters::codex::Codex;

/// The `result` of Codex 0.149.1's `initialize` response.
const INIT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/codex/initialize.json"
));

const LOGIN: &str = r#"{"type":"chatgptDeviceCode","loginId":"id-1","verificationUrl":"https://auth.openai.com/codex/device","userCode":"ABCD-EFGHI"}"#;

const START: &str = "\"account/login/start\"";

/// A response line to the request read, without `jsonrpc` as Codex writes it.
fn reply(result: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{}}}"#, result.trim())
}

fn completed(login_id: &str, success: bool) -> String {
    let error = if success {
        "null"
    } else {
        r#""Login was not completed""#
    };
    format!(
        r#"{{"method":"account/login/completed","params":{{"loginId":"{login_id}","success":{success},"error":{error},"onboardingEntrypoint":null}}}}"#
    )
}

/// Answers the handshake, and `account/login/start` with `lines`.
fn script(lines: Vec<String>) -> CliScript {
    CliScript {
        replies: vec![
            ("\"initialize\"".into(), vec![reply(INIT)]),
            (START.into(), lines),
        ],
        ..CliScript::default()
    }
}

fn enter_code() -> SignInStep {
    SignInStep::EnterCode {
        url: "https://auth.openai.com/codex/device".into(),
        code: "ABCD-EFGHI".into(),
    }
}

/// The lines the fake at `cli` read, parsed.
fn sent(cli: &Path) -> Vec<Value> {
    let recording = read_recording(cli).unwrap();
    let lines = recording.stdin.iter();
    lines.map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[tokio::test]
async fn a_device_code_signs_in() {
    let fake = Fake::new();
    let done = fake.dir.path().join("done");
    let own = completed("id-1", true);
    let cli = fake.cli(
        &Codex,
        &CliScript {
            waits: vec![(own.clone(), done.clone())],
            ..script(vec![
                reply(LOGIN),
                r#"{"id":"r1","method":"some/request","params":{}}"#.into(),
                // Someone else's: taken for ours, it would be a refusal.
                completed("id-2", false),
                own,
            ])
        },
    );
    let mut running = fake.sign_in(&Codex, None);
    assert_eq!(running.step().await, enter_code());
    let pid = read_recording(&cli).unwrap().pid;
    assert!(is_alive(pid));

    std::fs::write(&done, "").unwrap();
    assert_eq!(running.end().await, (Ok(()), vec![]));
    assert!(!is_alive(pid));

    let sent = sent(&cli);
    let start = sent.iter().find(|m| m["method"] == "account/login/start");
    assert_eq!(
        start.unwrap()["params"],
        json!({"type": "chatgptDeviceCode"})
    );
    let refused = sent.iter().find(|m| m["id"] == "r1");
    assert_eq!(refused.unwrap()["error"]["code"], -32601);
}

#[tokio::test]
async fn a_device_code_that_fails() {
    // Refused on the web page.
    let fake = Fake::new();
    let cli = fake.cli(
        &Codex,
        &script(vec![reply(LOGIN), completed("id-1", false)]),
    );
    let mut running = fake.sign_in(&Codex, None);
    assert_eq!(running.step().await, enter_code());
    assert_eq!(running.end().await, (Err(SignInError::Refused), vec![]));
    assert_gone(&[read_recording(&cli).unwrap().pid]).await;

    // It ends before it answers, and while the user is at the web page.
    let ended = Err(SignInError::Ended { code: Some(3) });
    for (lines, steps) in [(vec![], vec![]), (vec![reply(LOGIN)], vec![enter_code()])] {
        let fake = Fake::new();
        let ending = CliScript {
            exits: vec![(START.into(), 3)],
            ..script(lines)
        };
        fake.cli(&Codex, &ending);
        assert_eq!(fake.sign_in(&Codex, None).end().await, (ended, steps));
    }

    // It never answers.
    let fake = Fake::new();
    let cli = fake.cli(&Codex, &script(vec![]));
    let env = fake.env();
    let running = Running::start(|io| async move {
        let ctx = AgentCtx {
            env: &env,
            dir: None,
        };
        // Long enough for the fake to have started, so there is a process to see ended.
        sign_in_within(ctx, io, Duration::from_secs(10)).await
    });
    assert_eq!(running.end().await, (Err(SignInError::NoLink), vec![]));
    assert_gone(&[read_recording(&cli).unwrap().pid]).await;
}

#[tokio::test]
async fn an_answer_without_a_link() {
    let without = |key: &str| {
        let mut login: Value = serde_json::from_str(LOGIN).unwrap();
        login.as_object_mut().unwrap().remove(key);
        reply(&login.to_string())
    };
    for line in [
        r#"{"id":{{id}},"error":{"code":-32600,"message":"nope"}}"#.to_string(),
        without("loginId"),
        without("verificationUrl"),
        without("userCode"),
        reply(&LOGIN.replace("https://", "http://")),
        reply(&LOGIN.replace("https://", "javascript:")),
    ] {
        let fake = Fake::new();
        fake.cli(&Codex, &script(vec![line.clone()]));
        assert_eq!(
            fake.sign_in(&Codex, None).end().await,
            (Err(SignInError::NoLink), vec![]),
            "{line}"
        );
    }
}

#[tokio::test]
async fn runs_in_the_account_folder() {
    let fake = Fake::new();
    std::fs::write(fake.home.join("home-marker"), "").unwrap();
    let work = fake.dir.path().join(".codex-work");
    let cli = fake.cli(&Codex, &script(vec![reply(LOGIN)]));
    for dir in [None, Some(work.as_path())] {
        let mut running = fake.sign_in(&Codex, dir);
        assert_eq!(running.step().await, enter_code());
        running.cancel().await;
        let recording = read_recording(&cli).unwrap();
        assert_eq!(recording.args, ["app-server"]);
        assert!(recording.cwd.join("home-marker").is_file());
        assert_eq!(recording.env.get("CODEX_HOME").map(Path::new), dir);
    }
}

#[tokio::test]
async fn makes_only_the_default_folder() {
    check_folders(&Codex).await;
}

#[tokio::test]
async fn dropping_it_ends_the_cli() {
    check_dropping(&Codex, script(vec![reply(LOGIN)])).await;
}
