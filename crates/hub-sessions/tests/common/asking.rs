use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use hub_live::tool::{Approved, Asker, Called, Decision, ToolDef, ToolOutcome, ToolSource};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::live::{calls, prepared, write_script};
use super::{JSON, TestCore};

struct AskingSource(watch::Sender<u64>);

#[async_trait]
impl ToolSource for AskingSource {
    async fn tools(&self, _: &Asker, _: Option<&str>) -> Vec<ToolDef> {
        vec![ToolDef {
            service: "Jira".to_string(),
            name: "jira_edit".to_string(),
            title: Some("Edit issue".to_string()),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            annotations: None,
        }]
    }

    async fn call(&self, _: &Asker, _: &str, _: Value, approved: Option<Approved>) -> Called {
        match approved {
            None => Called::Ask,
            Some(_) => Called::Done(ToolOutcome::Ok("done".to_string())),
        }
    }

    async fn decide(&self, _: &Asker, _: &str) -> Decision {
        Decision::Ask
    }

    fn changed(&self) -> watch::Receiver<u64> {
        self.0.subscribe()
    }
}

pub fn asking_core(script: Value) -> TestCore {
    asking(super::start(), script)
}

pub fn asking(c: TestCore, script: Value) -> TestCore {
    let c = prepared(c, |c| {
        c.hooks_mut().tool_wait = Some(Duration::from_secs(1));
    });
    write_script(&c, script);
    let source = AskingSource(watch::Sender::new(0));
    c.state().set_tool_source(Arc::new(source));
    c
}

pub fn last_started_calls_tool(c: &TestCore) -> Value {
    let key = calls(c)
        .into_iter()
        .rfind(|call| call["call"] == "start")
        .and_then(|call| call["agentMcp"]["key"].as_str().map(str::to_string))
        .unwrap();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": "jira_edit", "arguments": {"issue": "A-1"}}});
    let auth = format!("Bearer {key}");
    let headers = [("Authorization", auth.as_str()), JSON];
    let r = c.req("POST", "/mcp", &headers, Some(&body.to_string()));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["result"].clone()
}
