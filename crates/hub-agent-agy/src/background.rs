//! agy's background work: the tool calls still open after agy ended its turn (DESIGN-19 D13,
//! D14). agy 1.5.27 keeps no list of its own, but two kinds of tool call stay `in_progress`
//! until the work is done, deleted or stopped:
//!
//! - `run_command` with `rawInput.IsDaemon: true` (a daemon command): `shell`, described by
//!   `rawInput.CommandLine`;
//! - `schedule` (a one-shot timer or a recurring schedule): `scheduled`, described by
//!   `rawInput.Prompt`.
//!
//! Other tool calls are not background work: `run_command` without a daemon (agy holds the
//! turn until it is done), `invoke_subagent` (done at once), `manage_task` and the rest. Nor is
//! a tool call whose `toolCallId` is `<uuid>:<id>` (a subagent's, forwarded for a permission
//! request). A call is written in on `pending` or `in_progress` with its `name` and `rawInput`,
//! and taken out on `completed` or `failed` by its id alone. Its `startedAt` is when it was
//! first seen here.
//!
//! Only the updates after `go_live` come here: a `session/load` replays old calls that never
//! end, and the old process's background work ended with it. So this is not
//! [`super::tools::Tools`]' list of open calls, which holds the replayed ones too.

use std::collections::HashMap;

use hub_agent_base::session::{BackgroundItem, BackgroundKind, valid_session_id};
use serde_json::Value;

#[cfg(test)]
mod tests;

/// The open tool calls that are background work, and the list last handed out.
#[derive(Default)]
pub(super) struct OpenCalls {
    /// By `toolCallId`.
    calls: HashMap<String, BackgroundItem>,
    /// The list last handed out; empty before the first.
    sent: Vec<BackgroundItem>,
}

impl OpenCalls {
    /// Takes in one update (only `tool_call` and `tool_call_update` count), first seen at
    /// `now_ms` (Unix milliseconds).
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

    /// The list of the open calls, by `startedAt` then id, when it differs from the one last
    /// handed out; it is then the one last handed out.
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

/// Whether `id` is `<uuid>:<id>`: a subagent's tool call.
pub(super) fn forwarded(id: &str) -> bool {
    id.split_once(':')
        .is_some_and(|(before, _)| valid_session_id(before))
}

/// The kind and description of a tool call `name` with `input` that is background work.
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
