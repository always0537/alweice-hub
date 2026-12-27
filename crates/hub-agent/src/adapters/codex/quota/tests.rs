//! Codex's quota, asked from a fake `codex`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::quota::{
    ExtraUsage, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow,
};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{CODEX_QUOTA, read_with};
use crate::adapters::codex::Codex;
use crate::adapters::codex::tests::{early_exit_codex, wait_gone};

/// The `result` of Codex 0.149.1's `initialize` response.
const INIT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/codex/initialize.json"
));

/// The `result` of Codex 0.149.1's `account/rateLimits/read` response.
const RATE_LIMITS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/codex/rate_limits.json"
));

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

fn limits_rule(line: String) -> (String, Vec<String>) {
    ("\"account/rateLimits/read\"".to_string(), vec![line])
}

fn unavailable(message: &str) -> QuotaError {
    QuotaError::unavailable(message)
}

/// A temporary home folder, an empty `bin/` that is the whole PATH, and a probe folder that
/// does not exist yet.
struct Fake {
    dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
    probe: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        let probe = dir.path().join("probe");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        Fake {
            dir,
            home,
            bin,
            probe,
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    fn codex_with(&self, script: CliScript) -> PathBuf {
        write_recording_cli(&self.bin, Codex.executable(), &script).unwrap()
    }

    /// A fake `codex` that answers `initialize`, and `account/rateLimits/read` with `line`.
    fn codex(&self, line: String) -> PathBuf {
        self.codex_with(CliScript {
            replies: vec![init_rule(), limits_rule(line)],
            ..CliScript::default()
        })
    }

    async fn read(&self, dir: Option<&Path>) -> Result<Quota, QuotaError> {
        CODEX_QUOTA.read(&self.env(), dir, &self.probe).await
    }
}

/// The `account/rateLimits/read` lines the fake CLI at `cli` read, parsed.
fn limit_reads(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["method"] == "account/rateLimits/read")
        .collect()
}

fn window(id: &str, used_bp: u64, resets_at: i64) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at: Some(resets_at),
    }
}

/// The recorded answer's extra usage.
const EXTRA: Option<ExtraUsage> = Some(ExtraUsage {
    available: false,
    spending_until: None,
});

fn main_group(windows: Vec<QuotaWindow>) -> Quota {
    Quota {
        extra: EXTRA,
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows,
        }],
    }
}

#[tokio::test]
async fn reads_both_windows() {
    let fake = Fake::new();
    let cli = fake.codex(reply(RATE_LIMITS));
    assert!(!fake.probe.exists());

    assert_eq!(
        fake.read(None).await,
        Ok(main_group(vec![
            window("5h", 0, 1_797_229_688),
            window("7d", 0, 1_797_816_488),
        ]))
    );

    let reads = limit_reads(&cli);
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(
        reads[0],
        json!({
            "jsonrpc": "2.0",
            "id": reads[0]["id"],
            "method": "account/rateLimits/read",
            "params": null,
        })
    );
    assert!(reads[0]["id"].is_u64(), "{reads:?}");
    let recording = read_recording(&cli).unwrap();
    // The probe folder did not exist before the read; the process ran in it.
    std::fs::write(fake.probe.join("probe-marker"), "").unwrap();
    assert!(recording.cwd.join("probe-marker").is_file());
    wait_gone(recording.pid);
}

#[tokio::test]
async fn reads_only_what_codex_gives() {
    let fake = Fake::new();
    fake.codex(reply(
        r#"{"rateLimits":{"primary":{"usedPercent":12.5,"windowDurationMins":10080,"resetsAt":1797800000},"secondary":null}}"#,
    ));
    assert_eq!(
        fake.read(None).await,
        Ok(Quota {
            extra: None,
            ..main_group(vec![window("7d", 1250, 1_797_800_000)])
        })
    );
}

#[tokio::test]
async fn no_windows_is_unavailable() {
    for result in [r#"{"rateLimits":{"primary":null,"secondary":null}}"#, "{}"] {
        let fake = Fake::new();
        fake.codex(reply(result));
        assert_eq!(
            fake.read(None).await,
            Err(unavailable("no rate limits reported")),
            "{result}"
        );
    }
}

/// The two rate limits errors seen as strings in the Codex 0.149.1 executable; neither was
/// recorded.
const SIGN_IN_ERRORS: [&str; 2] = [
    "chatgpt authentication required to read rate limits",
    "codex account authentication required to read rate limits",
];

const NO_ACCOUNT: &str = r#"{"account":null,"requiresOpenaiAuth":true}"#;

/// A fake `codex` whose `account/rateLimits/read` fails with `message`, and whose
/// `account/read` answers with `account_line` (no rule: never answered).
fn codex_failing(fake: &Fake, message: &str, account_line: Option<String>) -> PathBuf {
    let mut replies = vec![init_rule(), limits_rule(error_reply(message))];
    if let Some(line) = account_line {
        replies.push(("\"account/read\"".to_string(), vec![line]));
    }
    fake.codex_with(CliScript {
        replies,
        ..CliScript::default()
    })
}

/// The `account/read` lines the fake CLI at `cli` read, parsed.
fn account_reads(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["method"] == "account/read")
        .collect()
}

#[tokio::test]
async fn sign_in_errors_are_not_signed_in() {
    for message in SIGN_IN_ERRORS
        .into_iter()
        .chain(["please login first", "unexpected status 401 Unauthorized"])
    {
        let fake = Fake::new();
        let cli = codex_failing(&fake, message, Some(reply(NO_ACCOUNT)));
        assert_eq!(
            fake.read(None).await,
            Err(QuotaError::NotSignedIn),
            "{message}"
        );
        let reads = account_reads(&cli);
        assert_eq!(reads.len(), 1, "{message}: {reads:?}");
        assert_eq!(reads[0]["params"], json!({"refreshToken": false}));
    }
}

#[tokio::test]
async fn sign_in_errors_of_a_signed_in_account_are_unavailable() {
    for message in SIGN_IN_ERRORS {
        for account_line in [
            reply(r#"{"account":{"type":"apiKey"},"requiresOpenaiAuth":true}"#),
            error_reply("nope"),
        ] {
            let fake = Fake::new();
            codex_failing(&fake, message, Some(account_line.clone()));
            assert_eq!(
                fake.read(None).await,
                Err(unavailable(message)),
                "{message}, {account_line}"
            );
        }
    }
}

#[tokio::test]
async fn other_errors_are_unavailable() {
    for (message, expected) in [
        (
            "rate limits are not available for API key accounts",
            "rate limits are not available for API key accounts",
        ),
        ("boom user@example.com", "boom [email]"),
        // "not logged in" has no "login" in it.
        ("not logged in", "not logged in"),
    ] {
        let fake = Fake::new();
        // `account/read` would say signed out, but is not asked.
        let cli = codex_failing(&fake, message, Some(reply(NO_ACCOUNT)));
        assert_eq!(
            fake.read(None).await,
            Err(unavailable(expected)),
            "{message}"
        );
        assert!(account_reads(&cli).is_empty(), "{message}");
    }
}

#[tokio::test]
async fn reads_the_given_account() {
    let fake = Fake::new();
    let account = fake.dir.path().join(".codex-work");
    std::fs::create_dir_all(&account).unwrap();
    let cli = fake.codex(reply(RATE_LIMITS));

    assert!(fake.read(Some(&account)).await.is_ok());

    assert_eq!(
        read_recording(&cli)
            .unwrap()
            .env
            .get("CODEX_HOME")
            .map(String::as_str),
        Some(account.to_string_lossy().as_ref())
    );
}

#[tokio::test]
async fn early_exit_is_unavailable() {
    let fake = Fake::new();
    early_exit_codex(&fake.bin);
    assert_eq!(
        fake.read(None).await,
        Err(unavailable(
            "cannot start the agent's CLI: exit code 1: boom"
        ))
    );
}

#[tokio::test]
async fn a_stuck_read_times_out() {
    let fake = Fake::new();
    // `account/rateLimits/read` is never answered, and closing stdin does not end it.
    let cli = fake.codex_with(CliScript {
        replies: vec![init_rule()],
        stay_after_eof: true,
        ..CliScript::default()
    });
    // Long enough for the handshake: on a busy Windows machine the fake took 1.3 to 5 s to
    // start (its PowerShell starts slowly).
    let limit = Duration::from_secs(10);
    let started = Instant::now();
    let result = read_with(&fake.env(), None, &fake.probe, limit).await;
    let took = started.elapsed();

    assert_eq!(result, Err(unavailable("timed out")));
    assert!(
        took >= limit && took < limit + Duration::from_secs(3),
        "{took:?}"
    );
    assert_eq!(limit_reads(&cli).len(), 1);
    wait_gone(read_recording(&cli).unwrap().pid);
}
