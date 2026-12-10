//! Claude Code's stream-json messages as session events.

use serde_json::Value;

use super::ClaudeLive;
use super::control::py_truthy;
use crate::adapters::claude::tool_details::{tool_call_event, tool_result_event};
use crate::adapters::claude::transcript::py_strip;
use crate::session::{SessionEvent, TurnEnd};

/// The text of a `result` with `is_error`: its `errors` joined with `"; "`, else its `result`,
/// else a `subtype` other than `success`, else the HTTP status of an API error, else
/// `unknown error`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/query.py _error_result_text and
/// _errors.py _normalize_result_errors
pub(super) fn error_result_text(message: &Value) -> String {
    let errors: Vec<&str> = match message.get("errors") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let errors: Vec<&str> = errors
        .into_iter()
        .map(py_strip)
        .filter(|e| !e.is_empty())
        .collect();
    if !errors.is_empty() {
        return errors.join("; ");
    }
    if let Some(result) = message.get("result").and_then(Value::as_str) {
        let result = py_strip(result);
        if !result.is_empty() {
            return result.to_string();
        }
    }
    if let Some(subtype) = message.get("subtype").and_then(Value::as_str)
        && !subtype.is_empty()
        && subtype != "success"
    {
        return subtype.to_string();
    }
    match message.get("api_error_status") {
        None | Some(Value::Null) => "unknown error".to_string(),
        Some(status) => format!("API error (HTTP {})", super::control::py_str(status)),
    }
}

/// Whether a message comes from a sub-agent (its `parent_tool_use_id` is set): those are
/// skipped, as `history()` skips them.
fn from_subagent(message: &Value) -> bool {
    !matches!(message.get("parent_tool_use_id"), None | Some(Value::Null))
}

/// The blocks of a message's `message.content`, when it is a list.
fn blocks(message: &Value) -> &[Value] {
    message
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

impl ClaudeLive {
    /// Queues the events of a message of stdout that is not a control message.
    pub(super) fn take_message(&mut self, kind: &str, message: &Value) {
        match kind {
            "stream_event" if !from_subagent(message) => self.take_stream_event(message),
            "assistant" if !from_subagent(message) => {
                // Its text was handed out piece by piece from the `stream_event`s: only the
                // tool calls are taken from it.
                for block in blocks(message) {
                    if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                        continue;
                    }
                    let Some(id) = block.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    if self.tool_calls.contains_key(id) {
                        continue;
                    }
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    self.tool_calls.insert(id.to_string(), name.to_string());
                    let input = block.get("input").unwrap_or(&Value::Null);
                    self.queue.push_back(tool_call_event(id, name, input));
                }
            }
            "user" if !from_subagent(message) => {
                let results: Vec<&Value> = blocks(message)
                    .iter()
                    .filter(|block| {
                        block.get("type").and_then(Value::as_str) == Some("tool_result")
                    })
                    .collect();
                // The tool's structured result beside the message's content.
                // ported from claude-agent-sdk 0.2.190 _internal/message_parser.py parse_message
                // (UserMessage.tool_use_result)
                // It is the message's, not a block's: only with exactly one result can it be told
                // whose it is (the Hub's own rule, ADR-11-1).
                let structured = match results[..] {
                    [_] => message.get("tool_use_result"),
                    _ => None,
                };
                for block in results {
                    let name = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .and_then(|id| self.tool_calls.get(id))
                        .map(String::as_str);
                    if let Some(result) = tool_result_event(block, name, structured) {
                        self.queue.push_back(result);
                    }
                }
            }
            "system" => self.take_system(message),
            "result" => {
                let end = if self.interrupted {
                    TurnEnd::Interrupted
                } else if message.get("is_error").is_some_and(py_truthy) {
                    TurnEnd::Error {
                        message: error_result_text(message),
                    }
                } else {
                    TurnEnd::Done
                };
                self.interrupted = false;
                self.in_turn = false;
                self.queue.push_back(SessionEvent::TurnEnded(end));
            }
            _ => {}
        }
    }

    /// A partial message: the id of a message that starts, a piece of its text or of its
    /// thinking.
    fn take_stream_event(&mut self, message: &Value) {
        let Some(event) = message.get("event") else {
            return;
        };
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.message_id = event
                    .get("message")
                    .and_then(|m| m.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            Some("content_block_delta") => {
                let delta = event.get("delta").unwrap_or(&Value::Null);
                let field = |key: &str| delta.get(key).and_then(Value::as_str);
                match field("type") {
                    Some("text_delta") => {
                        let Some(text) = field("text").filter(|t| !t.is_empty()) else {
                            return;
                        };
                        let message_id = self.current_message_id();
                        self.queue.push_back(SessionEvent::Text {
                            message_id,
                            delta: text.to_string(),
                        });
                    }
                    // An empty piece (the thinking Claude Code hides) is not sent: the Hub's own
                    // rule (PRD-12 decision 1); the SDK hands `stream_event`s on as they are
                    // (claude-agent-sdk 0.2.190 _internal/message_parser.py parse_message).
                    Some("thinking_delta") => {
                        let Some(thinking) = field("thinking").filter(|t| !t.is_empty()) else {
                            return;
                        };
                        let message_id = self.current_message_id();
                        self.queue.push_back(SessionEvent::Thinking {
                            message_id,
                            delta: thinking.to_string(),
                        });
                    }
                    // `signature_delta`, `input_json_delta` and the rest.
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The id of the message being streamed: the one `message_start` named, or else a new
    /// `m<n>`, kept until the next `message_start`.
    fn current_message_id(&mut self) -> String {
        match &self.message_id {
            Some(id) => id.clone(),
            None => {
                self.unnamed += 1;
                let id = format!("m{}", self.unnamed);
                self.message_id = Some(id.clone());
                id
            }
        }
    }

    /// A `system` message: one with `permissionMode` names the mode in use (Claude Code
    /// 2.1.340 sends a `status` one whenever the mode changes, also when the agent leaves
    /// plan mode by itself), and `init` names the model in use (K14).
    fn take_system(&mut self, message: &Value) {
        if let Some(mode) = message.get("permissionMode").and_then(Value::as_str)
            && self.mode.as_deref() != Some(mode)
        {
            self.mode = Some(mode.to_string());
            self.queue.push_back(SessionEvent::ModeChanged {
                mode: mode.to_string(),
            });
        }
        if message.get("subtype").and_then(Value::as_str) != Some("init") {
            return;
        }
        let Some(resolved) = message.get("model").and_then(Value::as_str) else {
            return;
        };
        let current = self.model.as_deref();
        // The current model when it stands for this id (`default` and `opus` may both be the
        // same model), else the first that does, else the id as it is.
        let still_current = self
            .models
            .iter()
            .any(|m| Some(m.value.as_str()) == current && m.resolved.as_deref() == Some(resolved));
        if still_current {
            return;
        }
        let model = self
            .models
            .iter()
            .find(|m| m.resolved.as_deref() == Some(resolved))
            .map_or(resolved, |m| m.value.as_str())
            .to_string();
        if current != Some(model.as_str()) {
            self.model = Some(model.clone());
            self.queue.push_back(SessionEvent::ModelChanged { model });
        }
    }
}
