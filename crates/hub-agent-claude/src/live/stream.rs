use hub_agent_base::quota::{ExtraUsage, QuotaWindow};
use hub_agent_base::session::{SessionEvent, Trigger, TurnEnd};
use serde_json::{Map, Value};

use super::control::py_truthy;
use super::unread::{STOPPED_TO_READ, StepStop};
use super::{Asker, ClaudeLive, background};
use crate::tool_details::{tool_call_event, tool_result_event};
use crate::transcript::py_strip;

/// `modelUsage` also holds the models used in the background. claude-agent-sdk 0.2.190
/// _internal/message_parser.py parse_message hands on `usage` and `modelUsage` as they are
/// (`contextWindow` is types.py ModelUsage.contextWindow); adding up the last iteration is the
/// Hub's own.
pub(super) fn usage_of_result(message: &Value, model: Option<&str>) -> Option<(u64, u64)> {
    let last = message
        .get("usage")?
        .get("iterations")?
        .as_array()?
        .last()?;
    let count = |key: &str| last.get(key).and_then(Value::as_u64);
    let used = count("input_tokens")?
        .checked_add(count("cache_creation_input_tokens")?)?
        .checked_add(count("cache_read_input_tokens")?)?
        .checked_add(count("output_tokens")?)?;
    let size = message
        .get("modelUsage")?
        .get(model?)?
        .get("contextWindow")?
        .as_u64()
        .filter(|size| *size > 0)?;
    Some((used, size))
}

const QUOTA_WINDOWS: [(&str, &str); 2] = [("five_hour", "5h"), ("seven_day", "7d")];

/// `utilization` is a fraction (0.86 is 86 %), `resetsAt` unix seconds.
///
/// ported from claude-agent-sdk 0.2.191 _internal/message_parser.py parse_message (case
/// "rate_limit_event": rateLimitType, utilization, resetsAt)
///
/// Differences, on purpose:
/// 1. `status`, `uuid` and `session_id` are not required (the SDK raises `MessageParseError`): only
///    the quota fields are needed.
/// 2. The other `rateLimitType`s of types.py RateLimitType are dropped: the Hub shows only the 5h
///    and 7d windows.
/// 3. `unifiedWindows` is not in the SDK's types: it is what Claude Code 2.1.345 sends.
pub(super) fn quota_of_rate_limit(message: &Value) -> Option<Vec<QuotaWindow>> {
    let info = message.get("rate_limit_info")?.as_object()?;
    let mut windows = Vec::new();
    if let Some(unified) = info.get("unifiedWindows").and_then(Value::as_object) {
        for (name, id) in QUOTA_WINDOWS {
            if let Some(fields) = unified.get(name).and_then(Value::as_object) {
                windows.push(quota_window(id, fields)?);
            }
        }
    }
    if windows.is_empty() {
        let kind = info.get("rateLimitType").and_then(Value::as_str)?;
        let (_, id) = QUOTA_WINDOWS.into_iter().find(|(name, _)| *name == kind)?;
        windows.push(quota_window(id, info)?);
    }
    Some(windows)
}

/// The fields are Claude Code 2.1.345's; the SDK's types have only `overageStatus`. The top-level
/// `resetsAt` can be the extra usage's own, the end of its month.
pub(super) fn extra_of_rate_limit(message: &Value, windows: &[QuotaWindow]) -> Option<ExtraUsage> {
    let info = message.get("rate_limit_info")?.as_object()?;
    let flag = |name: &str| info.get(name).and_then(Value::as_bool);
    let status = info.get("overageStatus").and_then(Value::as_str);
    let using = flag("isUsingOverage") == Some(true);
    if !using && status.is_none() && flag("overageEnabled").is_none() {
        return None;
    }
    let refused = status == Some("rejected") || flag("overageEnabled") == Some(false);
    let known = status.is_some() || flag("overageEnabled") == Some(true);
    let spending_until = using.then(|| {
        let full = windows.iter().filter(|w| w.used_bp >= 10_000);
        let own = info.get("rateLimitType").and_then(Value::as_str) == Some("overage");
        full.filter_map(|w| w.resets_at)
            .max()
            .or_else(|| {
                info.get("resetsAt")
                    .and_then(Value::as_i64)
                    .filter(|_| !own)
            })
            .or_else(|| windows.iter().filter_map(|w| w.resets_at).min())
    });
    Some(ExtraUsage {
        available: using || (known && !refused),
        spending_until: spending_until.flatten(),
    })
}

fn quota_window(id: &str, fields: &Map<String, Value>) -> Option<QuotaWindow> {
    let utilization = fields
        .get("utilization")?
        .as_f64()
        .filter(|u| u.is_finite() && *u >= 0.0)?;
    let resets_at = match fields.get("resetsAt") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_i64()?),
    };
    Some(QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp: (utilization * 10000.0).round() as u64,
        resets_at,
    })
}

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

fn from_subagent(message: &Value) -> bool {
    !matches!(message.get("parent_tool_use_id"), None | Some(Value::Null))
}

/// Claude Code sends a `<synthetic>` message to say why a `/compact` did nothing. claude-agent-sdk
/// 0.2.193 _internal/message_parser.py parse_message hands it on as a plain AssistantMessage.
fn synthetic_text(message: &Value) -> Option<String> {
    let model = message.get("message")?.get("model")?.as_str()?;
    if model != "<synthetic>" {
        return None;
    }
    let texts: Vec<&str> = blocks(message)
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect();
    Some(texts.join("\n"))
}

/// The CLI says the user rejected the tool.
fn say_why_stopped(result: &mut SessionEvent) {
    if let SessionEvent::ToolResult {
        ok: false, output, ..
    } = result
    {
        let text = output.get_or_insert_default();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(STOPPED_TO_READ);
    }
}

fn blocks(message: &Value) -> &[Value] {
    message
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

impl ClaudeLive {
    pub(super) fn take_message(&mut self, kind: &str, message: &Value) {
        if kind == "assistant" {
            self.work.take_assistant(message);
        }
        match kind {
            "stream_event" if !from_subagent(message) => self.take_stream_event(message),
            "assistant" if !from_subagent(message) => {
                // The CLI may say this way why a manual compaction failed, after `compact_result`
                // when interrupted.
                if let Some(manual) = self.manual.as_mut()
                    && let Some(text) = synthetic_text(message)
                {
                    manual.synthetic = Some(text);
                }
                // The CLI already sent its text piece by piece as `stream_event`s.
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
                self.take_replay(message);
                let results: Vec<&Value> = blocks(message)
                    .iter()
                    .filter(|block| {
                        block.get("type").and_then(Value::as_str) == Some("tool_result")
                    })
                    .collect();
                // ported from claude-agent-sdk 0.2.190 _internal/message_parser.py parse_message
                // (UserMessage.tool_use_result). It is the message's, not a block's: only with
                // exactly one result can it be told whose.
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
                    if let Some(mut result) = tool_result_event(block, name, structured) {
                        if matches!(self.step_stop, StepStop::Asked | StepStop::Stopped) {
                            say_why_stopped(&mut result);
                        }
                        self.queue.push_back(result);
                    }
                }
            }
            "command_lifecycle" => self.take_lifecycle(message),
            "system" => self.take_system(message),
            "rate_limit_event" => {
                let windows = quota_of_rate_limit(message);
                let extra = extra_of_rate_limit(message, windows.as_deref().unwrap_or_default());
                let spending = extra.is_some_and(|e| e.spending_until.is_some());
                if windows.is_some() || spending {
                    let windows = windows.unwrap_or_default();
                    self.queue.push_back(SessionEvent::Quota { windows, extra });
                }
            }
            "result" => {
                let manual = self.manual.take();
                self.auto_running = false;
                if manual.as_ref().is_some_and(|m| !m.ended) {
                    self.queue
                        .push_back(SessionEvent::CompactEnded { ok: false });
                }
                let failed = manual.filter(|m| !m.ok).map(|m| {
                    m.error
                        .or(m.synthetic)
                        .unwrap_or_else(|| "compaction did not finish".to_string())
                });
                let step_stopped = self.step_stop == StepStop::Stopped;
                let goes_on = self.goes_on_after(message);
                let end = if self.interrupted || step_stopped {
                    TurnEnd::Interrupted
                } else if let Some(message) = failed {
                    TurnEnd::Error { message }
                } else if message.get("is_error").is_some_and(py_truthy) {
                    TurnEnd::Error {
                        message: error_result_text(message),
                    }
                } else {
                    TurnEnd::Done
                };
                self.interrupted = false;
                self.in_turn = goes_on;
                self.work.turn_ended();
                let usage = usage_of_result(message, self.init_model.as_deref());
                if let Some((used, size)) = usage {
                    self.queue.push_back(SessionEvent::Usage { used, size });
                }
                if !goes_on {
                    self.assume_read();
                    self.queue.push_back(SessionEvent::TurnEnded(end));
                }
                // The `iterations` of a manual compaction's `result` are empty, and the boundary's
                // `post_tokens` leave out the system prompt and tools.
                if std::mem::take(&mut self.usage_after_result) && usage.is_none() {
                    self.ask_usage();
                }
            }
            _ => {}
        }
    }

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
                    // Claude Code sends empty pieces for the thinking it hides. Difference, on
                    // purpose: they are not sent on, where claude-agent-sdk 0.2.190
                    // _internal/message_parser.py parse_message hands `stream_event`s on as they
                    // are.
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
                    _ => {}
                }
            }
            _ => {}
        }
    }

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

    /// Claude Code 2.1.340 sends a `status` with `permissionMode` whenever the mode changes, also
    /// when the agent leaves plan mode by itself.
    fn take_system(&mut self, message: &Value) {
        self.work.take_system(message, background::now_ms());
        if let Some(mode) = message.get("permissionMode").and_then(Value::as_str)
            && self.mode.as_deref() != Some(mode)
        {
            self.mode = Some(mode.to_string());
            self.queue.push_back(SessionEvent::ModeChanged {
                mode: mode.to_string(),
            });
        }
        self.take_compaction(message);
        self.take_state(message);
        if message.get("subtype").and_then(Value::as_str) != Some("init") {
            return;
        }
        if self.step_stop == StepStop::Resuming {
            self.step_stop = StepStop::No;
        }
        // The CLI started a turn by itself. Difference, on purpose: claude-agent-sdk 0.2.193
        // _internal/query.py _on_session_state goes by `session_state_changed`, but `running` does
        // not always come and `idle` often comes after the `result`; every turn has an `init`.
        if !self.in_turn {
            self.in_turn = true;
            self.queue.push_back(SessionEvent::TurnStarted {});
        }
        let Some(resolved) = message.get("model").and_then(Value::as_str) else {
            return;
        };
        self.init_model = Some(resolved.to_string());
        let current = self.model.as_deref();
        // `default` and `opus` may both stand for the same model.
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
            self.model_changed(model, Asker::Nobody);
        }
    }

    /// ported from claude-agent-sdk 0.2.205 _internal/query.py _on_session_state (which message, and
    /// that `idle` means nothing more runs)
    ///
    /// Claude Code 2.1.358 sends no `idle` between a `result` and a turn of its own that follows.
    fn take_state(&mut self, message: &Value) {
        let field = |key: &str| message.get(key).and_then(Value::as_str);
        if field("subtype") != Some("session_state_changed") {
            return;
        }
        self.tells_state = true;
        if field("state") == Some("idle") {
            self.queue.push_back(SessionEvent::Settled {});
        }
    }

    /// A manual compaction says `compacting` too, and a CLI may send no `compact_result`.
    /// claude-agent-sdk 0.2.193 _internal/message_parser.py parse_message hands these messages on
    /// as plain SystemMessage.
    fn take_compaction(&mut self, message: &Value) {
        let field = |key: &str| message.get(key).and_then(Value::as_str);
        let manual_runs = self.manual.as_ref().is_some_and(|m| !m.ended);
        if field("status") == Some("compacting") {
            if self.in_turn && !manual_runs && !self.auto_running {
                self.auto_running = true;
                self.queue.push_back(SessionEvent::CompactStarted {
                    trigger: Trigger::Auto,
                });
            }
            return;
        }
        match field("compact_result") {
            Some("success") => self.compaction_ended(true, None),
            Some("failed") => {
                let error = field("compact_error").map(str::to_string);
                self.compaction_ended(false, error);
            }
            _ => {}
        }
        if field("subtype") == Some("compact_boundary") {
            self.compaction_ended(true, None);
            self.usage_after_result = true;
        }
    }

    fn compaction_ended(&mut self, ok: bool, error: Option<String>) {
        if let Some(manual) = self.manual.as_mut().filter(|m| !m.ended) {
            manual.ended = true;
            manual.ok = ok;
            manual.error = error;
        } else if self.auto_running {
            self.auto_running = false;
        } else {
            return;
        }
        self.queue.push_back(SessionEvent::CompactEnded { ok });
    }
}
