use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::AgentEnv;

const ID1: &str = "8f1c2a4e-0000-4000-8000-000000000001";
const ID2: &str = "8f1c2a4e-0000-4000-8000-000000000002";
const ID3: &str = "8f1c2a4e-0000-4000-8000-000000000003";

fn env(home: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: None,
    }
}

fn ctx(env: &AgentEnv) -> AgentCtx<'_> {
    AgentCtx { env, dir: None }
}

fn write(path: &Path, script: &serde_json::Value) {
    std::fs::write(path, script.to_string()).unwrap();
}

fn designed_script() -> serde_json::Value {
    json!({
        "existing": [
            {"agentSessionId": ID1, "title": "Refactor main", "updatedAt": 1765180800},
            {"agentSessionId": ID2, "title": "", "updatedAt": null}
        ],
        "listError": null,
        "listHang": false,
        "history": {
            ID1: {
                "items": [{"type": "user", "text": "hi"}, {"type": "tool", "title": "Read a.rs", "ok": true}],
                "title": "Refactor main", "updatedAt": 1765181000
            },
            ID2: {"error": {"kind": "history_missing"}},
            ID3: {"hang": true}
        }
    })
}

#[tokio::test]
async fn script_answers_listing_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    assert_eq!(
        driver.list_existing(ctx(&env), dir.path()).await.unwrap(),
        [
            ExistingSession {
                agent_session_id: ID1.into(),
                title: "Refactor main".into(),
                updated_at: Some(1765180800),
            },
            ExistingSession {
                agent_session_id: ID2.into(),
                title: String::new(),
                updated_at: None,
            },
        ]
    );
    assert_eq!(
        driver.history(ctx(&env), ID1, dir.path()).await.unwrap(),
        Transcript {
            items: vec![
                Item::User {
                    text: "hi".into(),
                    sent: true,
                },
                Item::Tool {
                    title: "Read a.rs".into(),
                    ok: Some(true),
                    tool_call_id: None,
                },
            ],
            title: Some("Refactor main".into()),
            updated_at: Some(1765181000),
        }
    );
}

#[tokio::test]
async fn missing_keys_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"history": {ID1: {"items": [], "title": null}}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    assert_eq!(
        driver.list_existing(ctx(&env), dir.path()).await,
        Ok(vec![])
    );
    assert_eq!(
        driver.history(ctx(&env), ID1, dir.path()).await,
        Ok(Transcript {
            items: vec![],
            title: None,
            updated_at: None,
        })
    );
}

#[tokio::test]
async fn script_errors_map_to_driver_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());

    write(&path, &designed_script());
    assert_eq!(
        driver.history(ctx(&env), ID2, dir.path()).await,
        Err(DriverError::HistoryMissing)
    );
    assert_eq!(
        driver
            .history(
                ctx(&env),
                "8f1c2a4e-0000-4000-8000-000000000009",
                dir.path()
            )
            .await,
        Err(DriverError::HistoryMissing)
    );

    let cases = [
        (
            json!({"kind": "history_missing"}),
            DriverError::HistoryMissing,
        ),
        (json!({"kind": "cli_not_found"}), DriverError::CliNotFound),
        (
            json!({"kind": "spawn", "message": "exit code 1"}),
            DriverError::Spawn("exit code 1".into()),
        ),
        (
            json!({"kind": "protocol", "message": "bad"}),
            DriverError::Protocol("bad".into()),
        ),
        (
            json!({"kind": "rejected", "message": "no"}),
            DriverError::Rejected("no".into()),
        ),
        (
            json!({"kind": "exited", "message": "ignored"}),
            DriverError::Exited,
        ),
    ];
    for (error, want) in cases {
        write(
            &path,
            &json!({"listError": error, "history": {ID1: {"error": error}}}),
        );
        assert_eq!(
            driver.list_existing(ctx(&env), dir.path()).await,
            Err(want.clone()),
            "{error}"
        );
        assert_eq!(
            driver.history(ctx(&env), ID1, dir.path()).await,
            Err(want),
            "{error}"
        );
    }

    write(&path, &json!({"listError": {"kind": "nonsense"}}));
    assert!(matches!(
        driver.list_existing(ctx(&env), dir.path()).await,
        Err(DriverError::Protocol(_))
    ));
}

#[tokio::test]
async fn script_can_hang() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let history = driver.history(ctx(&env), ID3, dir.path());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), history)
            .await
            .is_err()
    );
    write(&path, &json!({"listHang": true}));
    let list = driver.list_existing(ctx(&env), dir.path());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), list)
            .await
            .is_err()
    );
    // Both calls were recorded before hanging.
    assert_eq!(driver.calls().len(), 2);
}

#[tokio::test]
async fn script_is_read_again_on_each_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    assert_eq!(
        driver
            .list_existing(ctx(&env), dir.path())
            .await
            .unwrap()
            .len(),
        2
    );
    write(
        &path,
        &json!({"existing": [{"agentSessionId": ID3, "title": "Later", "updatedAt": 5}]}),
    );
    assert_eq!(
        driver.list_existing(ctx(&env), dir.path()).await.unwrap(),
        [ExistingSession {
            agent_session_id: ID3.into(),
            title: "Later".into(),
            updated_at: Some(5),
        }]
    );
    assert_eq!(
        driver.history(ctx(&env), ID1, dir.path()).await,
        Err(DriverError::HistoryMissing)
    );
}

#[tokio::test]
async fn script_records_calls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let account = dir.path().join("account");
    let cwd_a = dir.path().join("work-a");
    let cwd_b = dir.path().join("work-b");
    let with_dir = AgentCtx {
        env: &env,
        dir: Some(&account),
    };
    let _ = driver.history(with_dir, ID1, &cwd_a).await;
    let _ = driver.list_existing(ctx(&env), &cwd_b).await;
    assert_eq!(
        driver.calls(),
        [
            ScriptCall::History {
                agent_session_id: ID1.into(),
                cwd: cwd_a,
                dir: Some(account),
            },
            ScriptCall::ListExisting {
                cwd: cwd_b,
                dir: None,
            },
        ]
    );
}

#[tokio::test]
async fn broken_script_is_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let is_protocol = |r: &Result<_, DriverError>| matches!(r, Err(DriverError::Protocol(m)) if m.starts_with("script: "));

    // Missing.
    assert!(is_protocol(
        &driver
            .list_existing(ctx(&env), dir.path())
            .await
            .map(|_| ())
    ));
    assert!(is_protocol(
        &driver.history(ctx(&env), ID1, dir.path()).await.map(|_| ())
    ));

    // Not JSON, and JSON of the wrong shape.
    for text in ["{not json", "[1, 2]", r#"{"existing": [{"title": 1}]}"#] {
        std::fs::write(&path, text).unwrap();
        assert!(
            is_protocol(
                &driver
                    .list_existing(ctx(&env), dir.path())
                    .await
                    .map(|_| ())
            ),
            "{text}"
        );
        assert!(
            is_protocol(&driver.history(ctx(&env), ID1, dir.path()).await.map(|_| ())),
            "{text}"
        );
    }

    // A history entry of the wrong shape.
    write(&path, &json!({"history": {ID1: {"items": "nope"}}}));
    assert!(is_protocol(
        &driver.history(ctx(&env), ID1, dir.path()).await.map(|_| ())
    ));
}
