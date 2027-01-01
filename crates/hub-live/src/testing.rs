use std::path::Path;

use crate::tool::Asker;

pub fn asker(session: &str, cwd: &Path) -> Asker {
    Asker {
        session: session.to_string(),
        agent: "agent".to_string(),
        kind: "kind".to_string(),
        cwd: cwd.to_path_buf(),
    }
}

pub const RUN_TO_NEW: &str = r#"{
    "id": "01KE0000000000000000000001",
    "schedule": {"id": "01JSCHEDULE", "name": "Daily work", "machine": "main-pc"},
    "text": "Run the daily-work skill.",
    "to": {"agentId": "01JAGENT", "cwd": "/w", "model": null}
}"#;

pub const RUN_TO_SESSION: &str = r#"{
    "id": "01KE0000000000000000000001",
    "schedule": {"id": "01JSCHEDULE", "name": "Daily work", "machine": "main-pc"},
    "text": "Run the daily-work skill.",
    "to": {"session": "01JSESSION"}
}"#;

pub const RUN_STATUS: &str = r#"{
    "id": "01KE0000000000000000000001",
    "session": "01JSESSION",
    "state": "working",
    "why": null
}"#;
