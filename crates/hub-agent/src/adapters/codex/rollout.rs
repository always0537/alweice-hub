//! Reading a conversation from Codex's own record of it (`<CODEX_HOME>/sessions/…/rollout-*.jsonl`,
//! one `{"timestamp","type","payload"}` per line) into the Hub's items.
//!
//! The record is read rather than `thread/read`'s turns because those have neither the commands
//! nor the reasoning (ADR-31-2). Commands are known only from the scripts the model ran
//! (`custom_tool_call` named `exec`), so a reopened conversation shows one card per script whose
//! output is what the script printed: accepted, it differs from a live session's cards. The
//! scripts are only scanned as text, never run or interpreted.

// Used by the session reader added next; until then only tests call it.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::Path;

use serde_json::{Map, Value, json};

use super::items::{todos, tool_call, tool_result};
use crate::session::{
    Cutter, DriverError, Folder, Item, SessionEvent, ToolKind, Trigger, TurnEnd, target_text,
};

/// What a script calls to run a command.
const EXEC_COMMAND: &str = "tools.exec_command(";
/// What a script calls to set the to-do list.
const UPDATE_PLAN: &str = "tools.update_plan(";
/// How the text a script printed starts when the script ran to its end.
const SCRIPT_COMPLETED: &str = "Script completed";

/// The conversation in the record at `path`, its paths shown relative to `cwd`. A line that
/// cannot be read is skipped (Codex may be writing the last one). A file that cannot be opened
/// is `HistoryMissing`.
pub(super) fn read(path: &Path, cwd: &Path) -> Result<Vec<Item>, DriverError> {
    let text = std::fs::read_to_string(path).map_err(|_| DriverError::HistoryMissing)?;
    let mut reader = Reader::new(cwd);
    for line in text.lines() {
        if let Ok(line) = serde_json::from_str::<Value>(line) {
            reader.line(&line);
        }
    }
    Ok(reader.folder.items())
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

struct Reader<'a> {
    cwd: &'a Path,
    folder: Folder,
    /// How many assistant messages have been read: each gets its own `m<n>`, so two in a row
    /// are two items.
    messages: u64,
    /// Whether the current turn has had a user message: a compaction after one happened by
    /// itself in the middle of the turn, one without is a turn of its own (`/compact`).
    user_in_turn: bool,
}

impl Reader<'_> {
    fn new(cwd: &Path) -> Reader<'_> {
        Reader {
            cwd,
            folder: Folder::new(),
            messages: 0,
            user_in_turn: false,
        }
    }

    fn push(&mut self, event: Option<SessionEvent>) {
        if let Some(event) = event {
            self.folder.push_event(&event);
        }
    }

    fn line(&mut self, line: &Value) {
        let Some(payload) = line.get("payload").filter(|p| p.is_object()) else {
            return;
        };
        match str_field(line, "type") {
            Some("event_msg") => self.event(payload),
            Some("response_item") => self.response_item(payload),
            Some("compacted") => {
                let trigger = if self.user_in_turn {
                    Trigger::Auto
                } else {
                    Trigger::Manual
                };
                self.folder
                    .push_event(&SessionEvent::CompactStarted { trigger });
                self.folder
                    .push_event(&SessionEvent::CompactEnded { ok: true });
            }
            _ => {}
        }
    }

    fn event(&mut self, payload: &Value) {
        match str_field(payload, "type") {
            Some("task_started") => self.user_in_turn = false,
            Some("task_complete") => self
                .folder
                .push_event(&SessionEvent::TurnEnded(TurnEnd::Done)),
            Some("turn_aborted") => self
                .folder
                .push_event(&SessionEvent::TurnEnded(TurnEnd::Interrupted)),
            Some("user_message") => {
                if let Some(text) = str_field(payload, "message") {
                    self.user_in_turn = true;
                    self.folder.push_user(text, true);
                }
            }
            Some("agent_message") => {
                if let Some(text) = str_field(payload, "message") {
                    self.messages += 1;
                    self.folder.push_event(&SessionEvent::Text {
                        message_id: format!("m{}", self.messages),
                        delta: text.to_string(),
                    });
                }
            }
            Some("patch_apply_end") => self.card(&file_change_item(payload)),
            Some("mcp_tool_call_end") => self.card(&mcp_item(payload)),
            Some("sub_agent_activity") if str_field(payload, "kind") == Some("started") => {
                self.card(&sub_agent_item(payload));
            }
            _ => {}
        }
    }

    /// A card made from an app-server item, the way a live session makes it.
    fn card(&mut self, item: &Value) {
        self.push(tool_call(item, self.cwd));
        self.push(tool_result(item, self.cwd));
    }

    fn response_item(&mut self, payload: &Value) {
        match str_field(payload, "type") {
            Some("custom_tool_call") if str_field(payload, "name") == Some("exec") => {
                let (Some(call_id), Some(script)) =
                    (str_field(payload, "call_id"), str_field(payload, "input"))
                else {
                    return;
                };
                for (k, steps) in plans_of(script).iter().enumerate() {
                    self.todo_card(&format!("{call_id}#todo{}", k + 1), steps);
                }
                if script.contains(EXEC_COMMAND) {
                    self.folder.push_event(&command_call(call_id, script));
                }
            }
            // The output of a script that made no command card finds no card and changes nothing.
            Some("custom_tool_call_output") => {
                if let Some(call_id) = str_field(payload, "call_id") {
                    let output = output_text(payload.get("output"));
                    self.folder.push_event(&command_result(call_id, output));
                }
            }
            _ => {}
        }
    }

    fn todo_card(&mut self, id: &str, steps: &[(String, String)]) {
        self.folder.push_event(&SessionEvent::ToolCall {
            tool_call_id: id.to_string(),
            title: "Update to-dos".to_string(),
            kind: Some(ToolKind::Todos),
            target: None,
            input: None,
            diff: None,
            todos: Some(todos(steps)),
            picture: None,
            truncated: false,
        });
        self.folder
            .push_event(&SessionEvent::plain_tool_result(id, true));
    }
}

/// The card of a script that runs a command: named by the first `cmd` it gives.
fn command_call(call_id: &str, script: &str) -> SessionEvent {
    let command = cmd_of(script);
    let title = match &command {
        Some(command) => format!("Run {command}"),
        None => "Run script".to_string(),
    };
    let mut cutter = Cutter::new();
    SessionEvent::ToolCall {
        tool_call_id: call_id.to_string(),
        title,
        kind: Some(ToolKind::Execute),
        target: command.as_deref().and_then(target_text),
        input: cutter.input(Some(script.to_string())),
        diff: None,
        todos: None,
        picture: None,
        truncated: cutter.truncated(),
    }
}

fn command_result(call_id: &str, output: String) -> SessionEvent {
    let ok = output.starts_with(SCRIPT_COMPLETED);
    let mut cutter = Cutter::new();
    SessionEvent::ToolResult {
        tool_call_id: call_id.to_string(),
        ok,
        output: cutter.output(Some(output)),
        diff: None,
        title: None,
        kind: None,
        target: None,
        todos: None,
        picture: None,
        truncated: cutter.truncated(),
    }
}

/// A script's output: a string as it is, or the texts of a list of `input_text` parts joined
/// as they are.
fn output_text(output: Option<&Value>) -> String {
    match output {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| str_field(part, "text"))
            .collect(),
        _ => String::new(),
    }
}

/// A `patch_apply_end` as the app-server's `fileChange` item. The record keeps the changes in
/// an object keyed by path; without serde_json's `preserve_order` its keys come back sorted,
/// so the first file of the card is the first in that order.
fn file_change_item(payload: &Value) -> Value {
    let changes: Vec<Value> = payload
        .get("changes")
        .and_then(Value::as_object)
        .map(|changes| {
            changes
                .iter()
                .map(|(path, change)| {
                    let kind = str_field(change, "type").unwrap_or_default();
                    let (kind, diff) = match kind {
                        "update" => (
                            json!({"type": "update", "move_path": change.get("move_path")}),
                            change.get("unified_diff"),
                        ),
                        _ => (json!({"type": kind}), change.get("content")),
                    };
                    json!({"path": path, "kind": kind, "diff": diff})
                })
                .collect()
        })
        .unwrap_or_default();
    let ok = payload.get("success").and_then(Value::as_bool) == Some(true);
    json!({
        "type": "fileChange",
        "id": payload.get("call_id"),
        "changes": changes,
        "status": if ok { "completed" } else { "failed" },
    })
}

/// An `mcp_tool_call_end` as the app-server's `mcpToolCall` item. The server and tool are the
/// invocation's, as Hub registered them, not the names the script called them by.
fn mcp_item(payload: &Value) -> Value {
    let invocation = payload.get("invocation");
    let field = |key: &str| invocation.and_then(|i| i.get(key)).cloned();
    let result = payload.get("result");
    let mut item = Map::new();
    item.insert("type".into(), json!("mcpToolCall"));
    item.insert("id".into(), payload.get("call_id").cloned().into());
    item.insert("server".into(), field("server").into());
    item.insert("tool".into(), field("tool").into());
    item.insert("arguments".into(), field("arguments").into());
    let ok = result.and_then(|r| r.get("Ok"));
    let failed =
        ok.is_none() || ok.and_then(|ok| ok.get("isError")).and_then(Value::as_bool) == Some(true);
    item.insert(
        "status".into(),
        json!(if failed { "failed" } else { "completed" }),
    );
    if let Some(Value::Object(ok)) = ok {
        let mut ok = ok.clone();
        ok.remove("isError");
        item.insert("result".into(), Value::Object(ok));
    }
    if let Some(err) = result.and_then(|r| r.get("Err")) {
        let message = match err {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        item.insert("error".into(), json!({"message": message}));
    }
    Value::Object(item)
}

/// A `sub_agent_activity` as the app-server's `subAgentActivity` item.
fn sub_agent_item(payload: &Value) -> Value {
    json!({
        "type": "subAgentActivity",
        "id": payload.get("event_id"),
        "kind": payload.get("kind"),
        "agentThreadId": payload.get("agent_thread_id"),
        "agentPath": payload.get("agent_path"),
    })
}

/// The command of a script's first `tools.exec_command(…)`: the first string given to its
/// `cmd` key. `None` when there is none.
fn cmd_of(script: &str) -> Option<String> {
    let start = script.find(EXEC_COMMAND)? + EXEC_COMMAND.len();
    values_of(call_args(&script[start..]), "cmd")
        .into_iter()
        .next()
}

/// The to-do list of each `tools.update_plan(…)` in a script, in order: the strings given to
/// `step` and to `status`, paired in the order they come. A call where none is found is left
/// out.
fn plans_of(script: &str) -> Vec<Vec<(String, String)>> {
    script
        .match_indices(UPDATE_PLAN)
        .filter_map(|(at, _)| {
            let args = call_args(&script[at + UPDATE_PLAN.len()..]);
            let steps: Vec<(String, String)> = values_of(args, "step")
                .into_iter()
                .zip(values_of(args, "status"))
                .collect();
            (!steps.is_empty()).then_some(steps)
        })
        .collect()
}

/// The arguments of a call whose `(` was just before `text`: up to the `)` that closes it,
/// strings skipped; all of `text` when it is never closed.
fn call_args(text: &str) -> &str {
    let mut depth = 0usize;
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        match c {
            '"' | '\'' | '`' => match string_at(text, i) {
                Some((_, end)) => {
                    i = end;
                    continue;
                }
                None => return text,
            },
            '(' => depth += 1,
            ')' if depth == 0 => return &text[..i],
            ')' => depth -= 1,
            _ => {}
        }
        i += c.len_utf8();
    }
    text
}

/// Whether `c` can be part of a JS name.
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The strings given to `key` in `text`, in order: `key: "…"`, `"key": '…'`, `'key':` with any
/// of the three quotes, white space allowed around the `:`. Strings elsewhere are skipped, so
/// a key spelled inside one does not count.
fn values_of(text: &str, key: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let (name, end) = match c {
            '"' | '\'' | '`' => match string_at(text, i) {
                Some(found) => found,
                None => break,
            },
            c if name_char(c) => {
                let len = text[i..].find(|c| !name_char(c)).unwrap_or(text.len() - i);
                (text[i..i + len].to_string(), i + len)
            }
            _ => {
                i += c.len_utf8();
                continue;
            }
        };
        i = end;
        if name != key {
            continue;
        }
        let rest = &text[i..];
        let Some(after_colon) = rest.trim_start().strip_prefix(':') else {
            continue;
        };
        let value_at = text.len() - after_colon.trim_start().len();
        if let Some((value, end)) = string_at(text, value_at) {
            values.push(value);
            i = end;
        }
    }
    values
}

/// The JS string literal whose opening quote (`"`, `'` or `` ` ``) is at byte `start` of
/// `text`: its value and the byte after its closing quote. `\\`, `\"`, `\'`, `` \` ``, `\n` and
/// `\t` are unescaped; any other `\x` is kept as its two characters. `None` when `start` is not
/// at a quote or the string is never closed.
fn string_at(text: &str, start: usize) -> Option<(String, usize)> {
    let mut chars = text.get(start..)?.char_indices();
    let quote = chars.next().map(|(_, c)| c)?;
    if !matches!(quote, '"' | '\'' | '`') {
        return None;
    }
    let mut value = String::new();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            return Some((value, start + at + c.len_utf8()));
        }
        if c != '\\' {
            value.push(c);
            continue;
        }
        let (_, escaped) = chars.next()?;
        match escaped {
            '\\' | '"' | '\'' | '`' => value.push(escaped),
            'n' => value.push('\n'),
            't' => value.push('\t'),
            other => {
                value.push('\\');
                value.push(other);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
