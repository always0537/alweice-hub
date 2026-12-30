//! agy 1.5.27 keeps no list of its background work. Only daemon commands and schedules stay
//! `in_progress` after the turn; `session/load` replays old calls that never end.

use std::collections::HashMap;

use hub_agent_base::session::{BackgroundItem, BackgroundKind, valid_session_id};
use serde_json::Value;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct OpenCalls {
    calls: HashMap<String, BackgroundItem>,
    sent: Vec<BackgroundItem>,
}

impl OpenCalls {
    pub(super) fn take(&mut self, update: &Value, now_ms: i64) {
        let field = |key: &str| update.get(key).and_then(Value::as_str);
        if !matches!(
            field("sessionUpdate"),
            Some("tool_call" | "tool_call_update")
        ) {
            return;
        }
        let Some(id) = field("toolCallId") else {
            return;
        };
        match field("status") {
            Some("completed" | "failed") => {
                self.calls.remove(id);
            }
            Some("pending" | "in_progress") => {
                if forwarded(id) {
                    return;
                }
                let input = update.get("rawInput").filter(|input| input.is_object());
                let (Some(name), Some(input)) = (field("name"), input) else {
                    return;
                };
                let Some((kind, description)) = background(name, input) else {
                    return;
                };
                let started_at = self
                    .calls
                    .get(id)
                    .and_then(|item| item.started_at)
                    .unwrap_or(now_ms);
                self.calls.insert(
                    id.to_string(),
                    BackgroundItem {
                        id: id.to_string(),
                        kind,
                        description,
                        started_at: Some(started_at),
                        stoppable: false,
                    },
                );
            }
            _ => {}
        }
    }

    pub(super) fn changed(&mut self) -> Option<Vec<BackgroundItem>> {
        let mut items: Vec<BackgroundItem> = self.calls.values().cloned().collect();
        items.sort_by(|a, b| {
            a.started_at
                .cmp(&b.started_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        if items == self.sent {
            return None;
        }
        self.sent = items.clone();
        Some(items)
    }
}

/// agy forwards a subagent's tool call as `<uuid>:<id>`, for a permission request.
pub(super) fn forwarded(id: &str) -> bool {
    id.split_once(':')
        .is_some_and(|(before, _)| valid_session_id(before))
}

fn background(name: &str, input: &Value) -> Option<(BackgroundKind, String)> {
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match name {
        "run_command" if input.get("IsDaemon") == Some(&Value::Bool(true)) => {
            Some((BackgroundKind::Shell, text("CommandLine")))
        }
        "schedule" => Some((BackgroundKind::Scheduled, text("Prompt"))),
        _ => None,
    }
}
