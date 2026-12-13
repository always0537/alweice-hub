//! Reading agy's quota: the parsing and classifying on their own, and the command against fake
//! `agy` CLIs (never the real one).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, Recording, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{AGY_QUOTA, OUTPUT_LIMIT, classify_output, parse_usage_output, read_capped, run_usage};
use crate::quota::{Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow};
use crate::{AgentEnv, AgentKind};

/// What agy 1.5.27 printed for `agy -p /usage --output-format json` (one line).
fn fixture() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/usage.json");
    std::fs::read_to_string(path)
        .unwrap()
        .trim_end()
        .to_string()
}

/// The fixture with `change` applied, as one line.
fn fixture_with(change: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = serde_json::from_str(&fixture()).unwrap();
    change(&mut value);
    value.to_string()
}

/// The bucket `index` of group `group` in a usage line.
fn bucket(value: &mut Value, group: usize, index: usize) -> &mut Value {
    &mut value["command"]["data"]["groups"][group]["buckets"][index]
}

fn w(id: &str, used_bp: u64, resets_at: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at,
    }
}

fn gemini(windows: Vec<QuotaWindow>) -> QuotaGroup {
    QuotaGroup {
        id: "gemini".to_string(),
        label: Some("Gemini".to_string()),
        title: Some(
            "Gemini Models: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen, \
             Orchestrator (Neon), Orchestrator (Carbon), Orchestrator (Argon)"
                .to_string(),
        ),
        windows,
    }
}

fn third_party(windows: Vec<QuotaWindow>) -> QuotaGroup {
    QuotaGroup {
        id: "3p".to_string(),
        label: Some("Claude/GPT".to_string()),
        title: Some("Claude and GPT models: Claude Opus 5.5, Claude Sonnet 5.5".to_string()),
        windows,
    }
}

/// The quota the fixture holds.
fn recorded_quota() -> Quota {
    Quota {
        groups: vec![
            gemini(vec![
                w("5h", 30, Some(1796966039)),
                w("7d", 514, Some(1797382941)),
            ]),
            third_party(vec![w("5h", 0, None), w("7d", 0, None)]),
        ],
    }
}

fn unavailable(message: &str) -> QuotaError {
    QuotaError::unavailable(message)
}

/// A temporary home folder, an empty `bin/` that is the whole PATH, and where the probe
/// folder goes (not made yet).
struct Fake {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
    probe: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        Fake {
            probe: dir.path().join("data").join("quota-probe"),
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

    /// Puts a fake `agy` in `bin/` that runs `script`.
    fn agy(&self, script: CliScript) -> PathBuf {
        write_recording_cli(&self.bin, super::Agy.executable(), &script).unwrap()
    }
}

/// Waits up to 20 seconds for the fake CLI's recording to name its grandchild.
async fn recording_with_grandchild(cli: &Path) -> Recording {
    let started = Instant::now();
    loop {
        if let Ok(recording) = read_recording(cli)
            && recording.grandchild_pid.is_some()
        {
            return recording;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "no recording");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Asserts the fake CLI and its grandchild end within 5 seconds.
async fn assert_gone(recording: &Recording) {
    let pids = [
        recording.pid,
        recording.grandchild_pid.expect("a grandchild"),
    ];
    let platform = hub_platform::native();
    let started = Instant::now();
    while pids.iter().any(|&pid| platform.is_alive(pid)) {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "still alive: {:?}",
            pids.iter()
                .filter(|&&p| platform.is_alive(p))
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn usage_command_is_fixed() {
    let fake = Fake::new();
    let cli = fake.agy(CliScript {
        stdout: vec![fixture()],
        ..CliScript::default()
    });
    assert!(!fake.probe.exists());

    let result = AGY_QUOTA.read(&fake.env(), None, &fake.probe).await;
    assert_eq!(result, Ok(recorded_quota()));

    let recording = read_recording(&cli).unwrap();
    assert_eq!(
        recording.args,
        [
            "-p",
            "/usage",
            "--output-format",
            "json",
            "--print-timeout",
            "20s"
        ]
    );
    assert_eq!(
        recording
            .env
            .get("AGY_CLI_DISABLE_AUTO_UPDATE")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        std::fs::canonicalize(&recording.cwd).unwrap(),
        std::fs::canonicalize(&fake.probe).unwrap()
    );
    assert!(recording.stdin.is_empty(), "{:?}", recording.stdin);
    assert_eq!(std::fs::read_dir(&fake.probe).unwrap().count(), 0);
}

#[tokio::test]
async fn usage_output_maps_to_quota() {
    let fake = Fake::new();
    fake.agy(CliScript {
        stdout: vec![fixture()],
        ..CliScript::default()
    });
    std::fs::create_dir_all(&fake.probe).unwrap();
    assert_eq!(
        AGY_QUOTA.read(&fake.env(), None, &fake.probe).await,
        Ok(recorded_quota())
    );
}

#[test]
fn usage_output_rules() {
    // Noise around the line, CRLF line ends.
    let noisy = format!(
        "Checking for updates...\r\n\r\n{}\r\n\r\ndone\r\n",
        fixture()
    );
    assert_eq!(parse_usage_output(&noisy), Ok(recorded_quota()));
    assert_eq!(
        classify_output(&noisy, "", Some(0), false),
        Ok(recorded_quota())
    );

    // A disabled bucket goes; a group with every bucket disabled goes.
    let line = fixture_with(|v| {
        bucket(v, 0, 1)["disabled"] = json!(true);
        bucket(v, 1, 0)["disabled"] = json!(true);
        bucket(v, 1, 1)["disabled"] = json!(true);
    });
    assert_eq!(
        parse_usage_output(&line),
        Ok(Quota {
            groups: vec![gemini(vec![w("7d", 514, Some(1797382941))])]
        })
    );

    // No group has a window left.
    let line = fixture_with(|v| {
        for (g, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            bucket(v, g, b)["disabled"] = json!(true);
        }
    });
    assert_eq!(parse_usage_output(&line), Ok(Quota { groups: Vec::new() }));

    // Windows other than 5h and weekly go; an epoch reset time is none.
    let line = fixture_with(|v| {
        bucket(v, 0, 1)["window"] = json!("daily");
        bucket(v, 0, 0)["reset_time"] = json!("1970-01-01T00:00:00Z");
    });
    assert_eq!(
        parse_usage_output(&line),
        Ok(Quota {
            groups: vec![
                gemini(vec![w("7d", 514, None)]),
                third_party(vec![w("5h", 0, None), w("7d", 0, None)]),
            ]
        })
    );

    // Remaining fractions to basis points used.
    for (remaining, used) in [
        (json!(0.9), 1000),
        (json!(0.95), 500),
        (json!(0), 10000),
        (json!(1.2), 0),
    ] {
        let line = fixture_with(|v| {
            bucket(v, 1, 1)["remaining_fraction"] = remaining.clone();
            v["command"]["data"]["groups"]
                .as_array_mut()
                .unwrap()
                .remove(0);
        });
        assert_eq!(
            parse_usage_output(&line),
            Ok(Quota {
                groups: vec![third_party(vec![w("5h", used, None), w("7d", 0, None)])]
            }),
            "{remaining}"
        );
    }

    // Another group: named by agy; no model list: the title is the name. 7d before 5h in the
    // output still shows 5h first.
    let line = fixture_with(|v| {
        v["command"]["data"]["groups"] = json!([{
            "name": "Other Models",
            "description": "Something else.",
            "buckets": [
                {"id": "other-weekly", "window": "weekly", "remaining_fraction": 0.5},
                {"id": "other-5h", "window": "5h", "remaining_fraction": 0.25,
                 "reset_time": "2026-12-11T05:13:59Z"},
            ],
        }]);
    });
    assert_eq!(
        parse_usage_output(&line),
        Ok(Quota {
            groups: vec![QuotaGroup {
                id: "other".to_string(),
                label: Some("Other Models".to_string()),
                title: Some("Other Models".to_string()),
                windows: vec![w("5h", 7500, Some(1796966039)), w("7d", 5000, None)],
            }]
        })
    );

    // A usage line without groups.
    let line = fixture_with(|v| v["command"]["data"] = json!("none"));
    assert_eq!(
        classify_output(&line, "", Some(0), false),
        Err(unavailable("unexpected usage output"))
    );
}

#[test]
fn usage_output_errors() {
    let classify = |stdout: &str, stderr: &str| classify_output(stdout, stderr, Some(1), false);
    let turn = Err(unavailable("usage ran a model turn"));

    // A model turn.
    assert_eq!(classify(r#"{"status":"SUCCESS","num_turns":1}"#, ""), turn);
    assert_eq!(
        classify(&fixture_with(|v| v["conversation_id"] = json!("c-1")), ""),
        turn
    );
    assert_eq!(
        classify(
            &fixture_with(|v| v["denied_actions"] = json!(["run_command"])),
            ""
        ),
        turn
    );

    // Signed out.
    for (stdout, stderr) in [
        (
            "",
            "Authentication required. Please visit the URL https://accounts.example.com/x to sign in",
        ),
        (r#"AGY_ERROR:{"status":"UNAUTHENTICATED"}"#, ""),
        ("", r#"AGY_ERROR:{"error_code":401}"#),
        ("", "Error: Not Logged In"),
    ] {
        assert_eq!(
            classify(stdout, stderr),
            Err(QuotaError::NotSignedIn),
            "{stdout}{stderr}"
        );
    }

    // Other structured errors.
    for (error, message) in [
        (
            r#"{"status":"PERMISSION_DENIED"}"#,
            "no Antigravity quota for this account",
        ),
        (
            r#"{"error_code":403}"#,
            "no Antigravity quota for this account",
        ),
        (r#"{"status":"RESOURCE_EXHAUSTED"}"#, "rate limited"),
        (r#"{"error_code":429}"#, "rate limited"),
        (r#"{"error_code":503}"#, "Antigravity server error"),
    ] {
        assert_eq!(
            classify("", &format!("AGY_ERROR:{error}")),
            Err(unavailable(message)),
            "{error}"
        );
    }
    // The first one known decides.
    assert_eq!(
        classify(
            "",
            "AGY_ERROR:{\"status\":\"WHATEVER\"}\nAGY_ERROR:{\"error_code\":429}\nAGY_ERROR:{\"error_code\":401}"
        ),
        Err(unavailable("rate limited"))
    );

    // Reported errors, masked.
    assert_eq!(
        classify(
            r#"{"status":"ERROR","error":"quota service down for a.b@example.com"}"#,
            ""
        ),
        Err(unavailable("quota service down for [email]"))
    );

    // Nothing printed, timed out, exit codes.
    assert_eq!(
        classify_output("", "", Some(0), false),
        Err(unavailable("agy reported no usage"))
    );
    assert_eq!(
        classify_output("", "", None, true),
        Err(unavailable("agy /usage timed out"))
    );
    assert_eq!(
        classify_output("", "starting\nboom\n\n", Some(3), false),
        Err(unavailable("agy exited with 3: boom"))
    );
    assert_eq!(
        classify_output("", "", Some(3), false),
        Err(unavailable("agy exited with 3"))
    );
}

#[tokio::test]
async fn usage_exit_code_and_stderr_reach_the_rules() {
    let fake = Fake::new();
    fake.agy(CliScript {
        stderr: vec!["starting".to_string(), "boom".to_string()],
        exit_code: 3,
        ..CliScript::default()
    });
    assert_eq!(
        AGY_QUOTA.read(&fake.env(), None, &fake.probe).await,
        Err(unavailable("agy exited with 3: boom"))
    );
}

#[tokio::test]
async fn usage_timeout_kills_the_group() {
    // No agy at all.
    let fake = Fake::new();
    match AGY_QUOTA.read(&fake.env(), None, &fake.probe).await {
        Err(QuotaError::Unavailable { message, .. }) => assert!(!message.is_empty()),
        other => panic!("{other:?}"),
    }

    let cli = fake.agy(CliScript {
        stay_after_eof: true,
        grandchild: true,
        ..CliScript::default()
    });
    // Long enough for the fake to start its grandchild before the group is killed: on a busy
    // Windows machine the grandchild took 1.3 to 5 s to appear (its PowerShell starts slowly).
    let timeout = Duration::from_secs(10);
    let started = Instant::now();
    let result = run_usage(&fake.env(), &fake.probe, timeout).await;
    let took = started.elapsed();
    assert_eq!(result, Err(unavailable("agy /usage timed out")));
    assert!(
        took >= timeout && took < timeout + Duration::from_secs(3),
        "{took:?}"
    );
    assert_gone(&read_recording(&cli).unwrap()).await;
}

#[tokio::test]
async fn dropping_the_read_kills_the_group() {
    let fake = Fake::new();
    let cli = fake.agy(CliScript {
        stay_after_eof: true,
        grandchild: true,
        ..CliScript::default()
    });
    let env = fake.env();
    let read = AGY_QUOTA.read(&env, None, &fake.probe);
    // The read is dropped once the fake has started its grandchild.
    let recording = tokio::select! {
        result = read => panic!("ended on its own: {result:?}"),
        recording = recording_with_grandchild(&cli) => recording,
    };
    assert_gone(&recording).await;
}

#[tokio::test]
async fn output_is_capped() {
    let output = format!("{}\n{}\n", "x".repeat(600 * 1024), fixture());
    let mut kept = Vec::new();
    read_capped(Some(output.as_bytes()), &mut kept).await;
    assert_eq!(kept.len(), OUTPUT_LIMIT);
    let stdout = String::from_utf8_lossy(&kept);
    assert!(matches!(
        classify_output(&stdout, "", Some(0), false),
        Err(QuotaError::Unavailable { .. })
    ));
}
