//! Signing in to Antigravity CLI, against a fake `agy` that prints what 1.6.3 does.

use hub_agent_base::adapters::sign_in::testing::{Fake, check_dropping, check_folders};
use hub_agent_base::sign_in::{SignInError, SignInStep};
use hub_platform::testing::{CliScript, read_recording};

use crate::adapters::agy::Agy;

const URL: &str = "https://accounts.google.com/o/oauth2/auth?client_id=x&state=y";

fn script() -> CliScript {
    CliScript {
        stdout: vec![
            "Open this URL in a browser to sign in with Google:".into(),
            "".into(),
            format!("  {URL}"),
            "".into(),
            "Paste the authorization code (or full callback URL) and press Enter:".into(),
        ],
        replies: vec![(
            "good".into(),
            vec!["Signed in as user@example.com (Google AI Pro).".into()],
        )],
        err_replies: vec![(
            "bad".into(),
            vec![
                r#"Error: token exchange failed: oauth2: "invalid_grant" "Malformed auth code.""#
                    .into(),
            ],
        )],
        exits: vec![("good".into(), 0), ("bad".into(), 1)],
        // Only the end of stdin gives this one.
        exit_code: 9,
        ..CliScript::default()
    }
}

fn paste_code() -> SignInStep {
    SignInStep::PasteCode { url: URL.into() }
}

#[tokio::test]
async fn a_code_signs_in_or_is_refused() {
    for (code, expected) in [
        ("4/good", Ok(())),
        ("4/bad", Err(SignInError::CodeRejected)),
    ] {
        let fake = Fake::new();
        let cli = fake.cli(&Agy, &script());
        let mut running = fake.sign_in(&Agy, None);
        assert_eq!(running.step().await, paste_code());
        running.send(code);
        assert_eq!(running.end().await, (expected, vec![]));
        assert_eq!(read_recording(&cli).unwrap().stdin, [code]);
    }
}

#[tokio::test]
async fn runs_without_updating() {
    let fake = Fake::new();
    std::fs::write(fake.home.join("home-marker"), "").unwrap();
    let cli = fake.cli(&Agy, &script());
    let mut running = fake.sign_in(&Agy, None);
    assert_eq!(running.step().await, paste_code());
    running.cancel().await;
    let recording = read_recording(&cli).unwrap();
    assert_eq!(recording.args, ["login", "--no-browser"]);
    assert!(recording.cwd.join("home-marker").is_file());
    assert_eq!(recording.env["AGY_CLI_DISABLE_AUTO_UPDATE"], "true");
}

#[tokio::test]
async fn makes_only_the_default_folder() {
    check_folders(&Agy).await;
}

#[tokio::test]
async fn dropping_it_ends_the_cli() {
    check_dropping(&Agy, script()).await;
}
