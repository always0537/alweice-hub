//! The details of a Claude tool card (DESIGN-07 I1): the kind of tool, what it acts on, its
//! input, its output and the diff of the file it changes. The Hub's own rule; the SDK has no
//! tool cards. A session's history and a live session both make their tool events here.

use serde_json::Value;

use super::tool_title::{first_string_field, tool_title};
use super::transcript::truthy;
use crate::session::{Cutter, SessionEvent, ToolDiff, ToolKind, input_json, target_text};

/// The kind of the tool `name`, and the field of its input that says what it acts on (`None`:
/// no field; [`ToolKind::Other`] takes the first string field instead):
///
/// | Tool | Kind | What it acts on |
/// | :--- | :--- | :--- |
/// | `Bash`, `PowerShell` | `execute` | `command` |
/// | `Read` | `read` | `file_path` |
/// | `Edit`, `MultiEdit` | `edit` | `file_path` |
/// | `Write` | `write` | `file_path` |
/// | `NotebookEdit` | `edit` | `notebook_path` |
/// | `Grep`, `Glob` | `search` | `pattern` |
/// | `WebFetch` | `fetch` | `url` |
/// | `WebSearch` | `web_search` | `query` |
/// | `Skill` | `skill` | `skill` |
/// | `Task`, `Agent` | `agent` | `description` |
/// | `TodoWrite`, `TaskCreate`, `TaskUpdate`, `TaskGet`, `TaskList` | `todos` | nothing |
/// | any other | `other` | the first string field |
fn kind_of(name: &str) -> (ToolKind, Option<&'static str>) {
    match name {
        "Bash" | "PowerShell" => (ToolKind::Execute, Some("command")),
        "Read" => (ToolKind::Read, Some("file_path")),
        "Edit" | "MultiEdit" => (ToolKind::Edit, Some("file_path")),
        "Write" => (ToolKind::Write, Some("file_path")),
        "NotebookEdit" => (ToolKind::Edit, Some("notebook_path")),
        "Grep" | "Glob" => (ToolKind::Search, Some("pattern")),
        "WebFetch" => (ToolKind::Fetch, Some("url")),
        "WebSearch" => (ToolKind::WebSearch, Some("query")),
        "Skill" => (ToolKind::Skill, Some("skill")),
        "Task" | "Agent" => (ToolKind::Agent, Some("description")),
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskGet" | "TaskList" => {
            (ToolKind::Todos, None)
        }
        _ => (ToolKind::Other, None),
    }
}

/// What a call to `name` with `input` acts on, by [`kind_of`]; each value is shown by
/// [`target_text`]. `None` when the field is missing or empty.
fn target_of(name: &str, input: &Value) -> Option<String> {
    match kind_of(name) {
        (ToolKind::Other, _) => first_string_field(input, target_text),
        (_, Some(key)) => input.get(key).and_then(Value::as_str).and_then(target_text),
        (_, None) => None,
    }
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The diff of a call to `name` with `input`, from the input alone (so it is there as soon as
/// the call is): `Edit` its `old_string` and `new_string`; `MultiEdit` each edit's, the
/// `old_string`s and the `new_string`s each joined in order with `\n\n`; `Write` no text before and its `content`
/// after. The path is the input's `file_path`. `None` for any other tool, or when a field is
/// missing.
fn diff_of(name: &str, input: &Value) -> Option<ToolDiff> {
    let path = str_field(input, "file_path")?.to_string();
    match name {
        "Edit" => Some(ToolDiff {
            path,
            old_text: Some(str_field(input, "old_string")?.to_string()),
            new_text: str_field(input, "new_string")?.to_string(),
        }),
        "MultiEdit" => {
            let edits = input.get("edits")?.as_array()?;
            let mut old = Vec::with_capacity(edits.len());
            let mut new = Vec::with_capacity(edits.len());
            for edit in edits {
                old.push(str_field(edit, "old_string")?);
                new.push(str_field(edit, "new_string")?);
            }
            Some(ToolDiff {
                path,
                old_text: Some(old.join("\n\n")),
                new_text: new.join("\n\n"),
            })
        }
        "Write" => Some(ToolDiff {
            path,
            old_text: None,
            new_text: str_field(input, "content")?.to_string(),
        }),
        _ => None,
    }
}

/// The `tool_call` of a `tool_use` block with `id`, `name` and `input`: the title
/// ([`tool_title`]), kind and target ([`kind_of`]), the diff ([`diff_of`]), and the input's
/// JSON when there is no diff (the diff shows the same text). Cut to the limits.
pub(super) fn tool_call_event(id: &str, name: &str, input: &Value) -> SessionEvent {
    let (kind, _) = kind_of(name);
    let diff = diff_of(name, input);
    let input_text = if diff.is_some() {
        None
    } else {
        input_json(input)
    };
    let mut cutter = Cutter::new();
    let diff = cutter.diff(diff);
    let input_text = cutter.input(input_text);
    SessionEvent::ToolCall {
        tool_call_id: id.to_string(),
        title: tool_title(name, input),
        kind: Some(kind),
        target: target_of(name, input),
        input: input_text,
        diff,
        todos: None,
        truncated: cutter.truncated(),
    }
}

/// The text of a `tool_result`'s `content`: a string as it is; of a list, its `text` blocks
/// joined with `\n` (images and other blocks are left out). `None` when there is no text.
fn output_of(content: Option<&Value>) -> Option<String> {
    match content? {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let texts: Vec<&str> = blocks
                .iter()
                .filter(|block| str_field(block, "type") == Some("text"))
                .filter_map(|block| str_field(block, "text"))
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n"))
        }
        _ => None,
    }
}

/// The `tool_result` of a `tool_result` block: failed when its `is_error` is truthy, with its
/// output ([`output_of`]) cut to the limit. `None` without a `tool_use_id`.
pub(super) fn tool_result_event(block: &Value) -> Option<SessionEvent> {
    let id = str_field(block, "tool_use_id")?;
    let mut cutter = Cutter::new();
    let output = cutter.output(output_of(block.get("content")));
    Some(SessionEvent::ToolResult {
        tool_call_id: id.to_string(),
        ok: !truthy(block.get("is_error")),
        output,
        diff: None,
        title: None,
        kind: None,
        target: None,
        todos: None,
        truncated: cutter.truncated(),
    })
}
