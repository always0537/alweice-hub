//! Signing in to Claude Code, against a fake `claude` that prints what 2.1.356 does.

use std::ffi::OsStr;
use std::path::Path;

use hub_agent_base::adapters::sign_in::testing::{Fake, check_dropping, check_folders, is_alive};
use hub_agent_base::sign_in::{SignInError, SignInStep};
use hub_platform::testing::{CliScript, read_recording};

use super::command;
use crate::adapters::claude::Claude;

const URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=x&state=y";

fn script() -> CliScript {
    CliScript {
        stdout: vec![
            "Opening browser to sign in…".into(),
            "If the browser didn't open, visit:".into(),
            URL.into(),
        ],
        prompt: "Paste code here if prompted > ".into(),
        replies: vec![("good#code".into(), vec!["Login successful.".into()])],
        err_replies: vec![
            (
                "half".into(),
                vec![
                    "That doesn't look like the full code. Copy all of it, including the # in \
                     the middle."
                        .into(),
                ],
            ),
            (
                "https://claude.ai/".into(),
                vec!["That's a web address, not the code.".into()],
            ),
            (
                "http://localhost".into(),
                vec!["That address only works in a browser on this machine.".into()],
            ),
            (
                "123456".into(),
                vec!["That looks like a verification code.".into()],
            ),
            (
                "bad#code".into(),
                vec![
                    "Couldn't log in: That code wasn't accepted. It may be incomplete, expired, \
                     already used, or from an earlier sign-in attempt. Sign in again to get a \
                     new code."
                        .into(),
                ],
            ),
        ],
        exits: vec![("good#code".into(), 0), ("bad#code".into(), 1)],
        // Only the end of stdin gives this one.
        exit_code: 9,
        ..CliScript::default()
    }
}

fn paste_code() -> SignInStep {
    SignInStep::PasteCode { url: URL.into() }
}

#[tokio::test]
async fn a_code_signs_in() {
    let fake = Fake::new();
    let cli = fake.cli(&Claude, &script());
    let mut running = fake.sign_in(&Claude, None);
    assert_eq!(running.step().await, paste_code());
    running.send("good#code");
    assert_eq!(running.end().await, (Ok(()), vec![]));
    assert_eq!(read_recording(&cli).unwrap().stdin, ["good#code"]);
}

#[tokio::test]
async fn an_incomplete_code_can_be_pasted_again() {
    let fake = Fake::new();
    let cli = fake.cli(&Claude, &script());
    let mut running = fake.sign_in(&Claude, None);
    assert_eq!(running.step().await, paste_code());
    for code in [
        "half",
        "half again",
        URL,
        "http://localhost:12345/callback?code=x&state=y",
        "123456",
    ] {
        running.send(code);
        assert_eq!(running.step().await, SignInStep::IncompleteCode);
        assert!(is_alive(read_recording(&cli).unwrap().pid));
    }
    running.send("good#code");
    assert_eq!(running.end().await, (Ok(()), vec![]));
}

#[tokio::test]
async fn a_refused_code_fails() {
    let fake = Fake::new();
    fake.cli(&Claude, &script());
    let mut running = fake.sign_in(&Claude, None);
    assert_eq!(running.step().await, paste_code());
    running.send("bad#code");
    // The steps are left to the runner's own test: a fake that takes longer than
    // `REFUSAL_LIMIT` to end on a busy machine would add one here.
    assert_eq!(running.end().await.0, Err(SignInError::CodeRejected));
}

#[tokio::test]
async fn runs_in_the_account_folder() {
    let fake = Fake::new();
    std::fs::write(fake.home.join("home-marker"), "").unwrap();
    let work = fake.dir.path().join(".claude-work");
    let cli = fake.cli(&Claude, &script());
    for dir in [None, Some(work.as_path())] {
        let mut running = fake.sign_in(&Claude, dir);
        assert_eq!(running.step().await, paste_code());
        running.cancel().await;
        let recording = read_recording(&cli).unwrap();
        assert_eq!(recording.args, ["auth", "login"]);
        assert!(recording.cwd.join("home-marker").is_file());
        assert_eq!(
            recording.env.get("CLAUDE_CONFIG_DIR").map(Path::new),
            dir,
            "{dir:?}"
        );
        assert!(!recording.env.contains_key("CLAUDECODE"));
    }

    // Removed also when this process has none to pass on.
    let removed = |name: &str, dir: Option<&Path>| {
        command(Path::new("x"), &fake.home, dir)
            .as_std()
            .get_envs()
            .any(|(key, value)| key == OsStr::new(name) && value.is_none())
    };
    assert!(removed("CLAUDECODE", None));
    assert!(removed("CLAUDECODE", Some(&work)));
    assert!(removed("CLAUDE_CONFIG_DIR", None));
}

#[tokio::test]
async fn makes_only_the_default_folder() {
    check_folders(&Claude).await;
}

#[tokio::test]
async fn dropping_it_ends_the_cli() {
    check_dropping(&Claude, script()).await;
}
