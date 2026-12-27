//! Claude Code's stream-json messages as session events.

use hub_agent_base::quota::{ExtraUsage, QuotaWindow};
use hub_agent_base::session::{SessionEvent, Trigger, TurnEnd};
use serde_json::{Map, Value};

use super::control::py_truthy;
use super::unread::{STOPPED_TO_READ, StepStop};
use super::{ClaudeLive, background};
use crate::adapters::claude::tool_details::{tool_call_event, tool_result_event};
use crate::adapters::claude::transcript::py_strip;

/// The context a turn ended with, `(used, size)`, from its `result`: `used` is the sum of
/// `input_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens` and
/// `output_tokens` of the last of `usage.iterations`, `size` the `contextWindow` of
/// `modelUsage[model]`, `model` being the id the last `system` `init` named (`modelUsage`
/// also holds the models used in the background). `None` when there is no model yet, it is
/// not in `modelUsage`, `iterations` is empty, any of these is missing or not a non-negative
/// integer, the sum overflows, or the size is 0.
///
/// `usage` and `modelUsage` are handed on as they are by claude-agent-sdk 0.2.190
/// _internal/message_parser.py parse_message (`result`: `usage=data.get("usage")`,
/// `model_usage=data.get("modelUsage")`); `contextWindow` is types.py ModelUsage.contextWindow.
/// Adding up the last iteration's four counts is the Hub's own rule (ADR-12-2); the SDK has
/// none.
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

/// The names of the quota windows the Hub shows, in `rate_limit_info`, and their ids, in order.
const QUOTA_WINDOWS: [(&str, &str); 2] = [("five_hour", "5h"), ("seven_day", "7d")];

/// The quota windows of a `rate_limit_event` (`message` is the whole line), in the order
/// `5h`, `7d` (DESIGN-17 I1):
/// - `rate_limit_info.unifiedWindows`, when it is an object: each of `five_hour` and
///   `seven_day` that is an object is a window, from its `utilization` and `resetsAt`;
/// - when that gives none: the top-level `rateLimitType`, when it is `five_hour` or
///   `seven_day`, is one window, from the top-level `utilization` and `resetsAt`.
///
/// `utilization` must be a finite, non-negative number (a fraction: 0.86 is 86 %), turned into
/// basis points rounded to the nearest (half away from zero); `resetsAt` is unix seconds, an
/// integer, or missing or `null` when unknown. `None` when `rate_limit_info` is not an object,
/// a field used is of the wrong type, or no window is found.
///
/// ported from claude-agent-sdk 0.2.191 _internal/message_parser.py parse_message
/// (case "rate_limit_event": rateLimitType, utilization, resetsAt). Where the Hub differs:
/// 1. `rate_limit_info.status`, `uuid` and `session_id` are not required (the SDK raises
///    `MessageParseError` without them): only the quota fields are needed (DESIGN-17 I1);
/// 2. the other `rateLimitType`s of types.py RateLimitType (`seven_day_opus`,
///    `seven_day_sonnet`, `overage`) are dropped: the Hub shows only the 5h and 7d windows;
/// 3. `unifiedWindows` is not in the SDK's types: it is what Claude Code 2.1.345 sends
///    (PRD-17 recording), and reading it is the Hub's own rule.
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

/// What a `rate_limit_event` says of the account's extra usage (PRD-58): `isUsingOverage`,
/// `overageEnabled` and `overageStatus` of its `rate_limit_info`, as Claude Code 2.1.345 sends
/// them. `None` when they do not tell whether there is any. `windows` are the event's.
///
/// The Hub's own rule: the SDK's types have only the `overageStatus`, which it passes on.
/// While extra usage is used, the plan can be used again once its full windows have reset. With
/// none full, a model's own limit is, whose reset is the top-level `resetsAt` (not when that is
/// the extra usage's own, the end of its month).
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

/// One window from its `utilization` and `resetsAt` (see [`quota_of_rate_limit`]).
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
        // Finite and non-negative, so the cast does not wrap (it saturates past `u64::MAX`).
        used_bp: (utilization * 10000.0).round() as u64,
        resets_at,
    })
}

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

/// Whether a message comes from a sub-agent (its `parent_tool_use_id` is set): its text,
/// thinking and tool cards are skipped, as `history()` skips them; only the names of its tool
/// calls are read, to tell monitors apart (DESIGN-19 D2).
fn from_subagent(message: &Value) -> bool {
    !matches!(message.get("parent_tool_use_id"), None | Some(Value::Null))
}

/// The text of a `<synthetic>` assistant message (`message.model`): the text of its `text`
/// blocks joined with `\n`. `None` for any other message. Claude Code sends one to say why a
/// `/compact` did nothing (`Error: No messages to compact`, `Compaction canceled.`).
///
/// The Hub's own rule (PRD-21): claude-agent-sdk 0.2.193 _internal/message_parser.py
/// parse_message hands it on as a plain AssistantMessage, its model `<synthetic>`.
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

/// Adds [`STOPPED_TO_READ`] as the last line of the output of a tool that failed. The Hub's own
/// rule (PRD-49): the CLI says the user rejected the tool. After the output was cut to size, so
/// the line is always there.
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
        if kind == "assistant" {
            // A sub-agent's too: a monitor it starts is told apart by its tool call.
            self.work.take_assistant(message);
        }
        match kind {
            "stream_event" if !from_subagent(message) => self.take_stream_event(message),
            "assistant" if !from_subagent(message) => {
                // Why a manual compaction failed, when the CLI says so this way (it comes
                // after `compact_result` when interrupted). Not an event of its own.
                if let Some(manual) = self.manual.as_mut()
                    && let Some(text) = synthetic_text(message)
                {
                    manual.synthetic = Some(text);
                }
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
                self.take_replay(message);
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
                    if let Some(mut result) = tool_result_event(block, name, structured) {
                        // Not in `MayStop`: a tool that fails there may have failed by itself,
                        // and only the `result` after it tells.
                        if matches!(self.step_stop, StepStop::Asked | StepStop::Stopped) {
                            say_why_stopped(&mut result);
                        }
                        self.queue.push_back(result);
                    }
                }
            }
            "command_lifecycle" => self.take_lifecycle(message),
            "system" => self.take_system(message),
            // A sub-agent's too: the quota is the account's, whoever's turn it is.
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
                // A manual compaction ends with its turn: one the CLI said nothing of the end
                // of failed (the Hub's own rule, PRD-21).
                let manual = self.manual.take();
                self.auto_running = false;
                if manual.as_ref().is_some_and(|m| !m.ended) {
                    self.queue
                        .push_back(SessionEvent::CompactEnded { ok: false });
                }
                // An interrupt is not a failure (PRD-21 decision 13); a manual compaction that
                // did not succeed fails its turn, the reason being the CLI's `compact_error`,
                // else its `<synthetic>` text.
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
                // Whether the turn was done, interrupted or failed.
                let usage = usage_of_result(message, self.init_model.as_deref());
                if let Some((used, size)) = usage {
                    self.queue.push_back(SessionEvent::Usage { used, size });
                }
                if !goes_on {
                    self.assume_read();
                    self.queue.push_back(SessionEvent::TurnEnded(end));
                }
                // A compaction's `result` with no usage (a manual one's `iterations` is
                // empty): the context left is asked for, so it comes after `TurnEnded`. After
                // the `result`, as recorded (Claude Code 2.1.345); not from the boundary's
                // `post_tokens`, which leave out the system prompt and tools (the Hub's own
                // rule, PRD-21).
                if std::mem::take(&mut self.usage_after_result) && usage.is_none() {
                    self.ask_usage();
                }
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
    /// plan mode by itself), and `init` names the model in use (K14). `task_started`,
    /// `task_updated`, `task_notification` and `background_tasks_changed` feed the background
    /// work list (DESIGN-19 D2); `status` `compacting`, `compact_result` and
    /// `compact_boundary` are a compaction's start and end ([`ClaudeLive::take_compaction`]);
    /// an `init` while no turn runs is a turn the CLI started by itself: `turn_started`
    /// (DESIGN-19 D1).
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
        if message.get("subtype").and_then(Value::as_str) != Some("init") {
            return;
        }
        // What the CLI goes on with has started, the unread prompts or not.
        if self.step_stop == StepStop::Resuming {
            self.step_stop = StepStop::No;
        }
        // An `init` while no turn runs: the CLI started a turn by itself (a background task
        // that ended woke it). The Hub's own rule (DESIGN-19 D1): claude-agent-sdk 0.2.193
        // _internal/query.py _on_session_state tells a run from `session_state_changed`
        // (`running`, `idle`), but `running` does not always come and `idle` often comes
        // after the `result`, when the core may have started the next turn; every turn has an
        // `init`. Its end is still only its `result`.
        if !self.in_turn {
            self.in_turn = true;
            self.queue.push_back(SessionEvent::TurnStarted {});
        }
        let Some(resolved) = message.get("model").and_then(Value::as_str) else {
            return;
        };
        // Before any return: a turn's usage is read by this id, the same model or not.
        self.init_model = Some(resolved.to_string());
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

    /// A compaction's signals in a `system` message (PRD-21):
    /// - `status` `compacting`: an automatic compaction starts, when a turn runs and no
    ///   compaction does (a manual one says it too). Outside a turn it is not one: compaction
    ///   events only come within a turn;
    /// - `compact_result` `success` or `failed`: the compaction that runs ends so (a manual
    ///   one keeps the `compact_error`);
    /// - `compact_boundary`: the compaction that runs, if the CLI did not say it ended,
    ///   succeeded (a CLI that sends no `compact_result`); the context is asked for after the
    ///   turn's `result` when that has no usage.
    ///
    /// The Hub's own rule: claude-agent-sdk 0.2.193 _internal/message_parser.py parse_message
    /// hands `system` `status` and `compact_boundary` on as plain SystemMessage.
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

    /// The compaction that runs, if any, ended (`ok`, with the CLI's `error` when it failed).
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
