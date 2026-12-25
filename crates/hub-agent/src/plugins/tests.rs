use serde_json::json;

use super::*;
use crate::AgentEnv;

#[test]
fn the_marker_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut marker = Marker {
        plugin: "jira".into(),
        marketplace: "01JMARKET".into(),
        marketplace_name: "qa".into(),
        commit: "0a1b2c3".into(),
        packed_at: "2026-12-24T16:18:28Z".into(),
        hub: "01JHUB".into(),
        content: None,
    };
    let text = serde_json::to_string(&marker).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({
            "plugin": "jira",
            "marketplace": "01JMARKET",
            "marketplaceName": "qa",
            "commit": "0a1b2c3",
            "packedAt": "2026-12-24T16:18:28Z",
            "hub": "01JHUB",
        })
    );
    std::fs::write(dir.path().join(".alweice-hub.json"), text).unwrap();
    assert_eq!(Marker::read(dir.path()).as_ref(), Some(&marker));

    marker.content = Some("c0de".into());
    let json = serde_json::to_value(&marker).unwrap();
    assert_eq!(json["content"], "c0de");
    std::fs::write(dir.path().join(".alweice-hub.json"), json.to_string()).unwrap();
    assert_eq!(Marker::read(dir.path()), Some(marker));
}

#[test]
fn a_broken_marker_is_none() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Marker::read(dir.path()), None);
    for broken in ["", "{", "[]", r#"{"plugin":"jira"}"#] {
        std::fs::write(dir.path().join(MARKER_FILE), broken).unwrap();
        assert_eq!(Marker::read(dir.path()), None, "{broken:?}");
    }
}

#[test]
fn the_message_is_the_json_one_or_the_last_line_of_stderr() {
    let said = |stdout: &str, stderr: &str| {
        message_of(&Finished {
            stdout: stdout.into(),
            stderr: stderr.into(),
            code: Some(1),
            timed_out: false,
        })
    };
    let json = "{\n  \"outcome\": \"failed\",\n  \"message\": \"no, ask a@b.example\"\n}\n";
    assert_eq!(said(json, "other\n").as_deref(), Some("no, ask [email]"));
    assert_eq!(
        said("", "WARNING: old\nError: it broke\n\n").as_deref(),
        Some("Error: it broke")
    );
    assert_eq!(said(r#"{"message":""}"#, "why\r\n").as_deref(), Some("why"));
    assert_eq!(said("done", ""), None);
    assert_eq!(said("[]", " \n"), None);
}

#[tokio::test]
async fn an_unsupported_agent_refuses_everything() {
    let env = AgentEnv {
        home: "/nowhere".into(),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let hub = Hub {
        id: "id",
        market: "market",
        store: Path::new("/store"),
        work: Path::new("/work"),
    };
    let driver: &dyn PluginDriver = &UNSUPPORTED;
    assert!(!driver.usable(&BTreeMap::new()));
    assert!(driver.list(ctx, hub).await.is_err());
    assert!(driver.turn_on(ctx, hub, "demo", true).await.is_err());
    assert!(driver.turn_off(ctx, hub, "demo").await.is_err());
    assert!(driver.remove(ctx, hub, "demo").await.is_err());
    assert!(driver.install_copy(ctx, hub, "demo").await.is_err());
    assert!(driver.set_on(ctx, hub, "demo", false).await.is_err());
    assert!(driver.remove_own(ctx, hub, "demo", "team").await.is_err());
    let backup = Path::new("/backup");
    assert!(driver.back_up(ctx, "demo", backup).await.is_err());
    assert!(driver.put_back(ctx, hub, "demo", backup).await.is_err());
}
