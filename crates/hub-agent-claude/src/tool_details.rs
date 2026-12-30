//! The details of a Claude tool card (DESIGN-07 I1): the kind of tool, what it acts on, its
//! input, its output and the diff of the file it changes. The Hub's own rule; the SDK has no
//! tool cards. A session's history and a live session both make their tool events here.

use hub_agent_base::agent_mcp::{RENDER_HTML, SERVER_NAME, TEAM_TOOLS};
use hub_agent_base::session::{
    Cutter, SessionEvent, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind, ToolTodos, input_json,
    picture_card, shown_picture, target_text, team_card,
};
use serde_json::Value;

use super::tool_title::{first_string_field, tool_title};
use super::transcript::truthy;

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
/// | `mcp__alweice-hub__render_html` ([`is_picture_tool`]) | `picture` | its title, else its file |
/// | `mcp__alweice-hub__` and a tool for teams ([`is_team_tool`]) | `team` | the tool's name |
/// | any other | `other` | the first string field |
fn kind_of(name: &str) -> (ToolKind, Option<&'static str>) {
    match name {
        name if is_picture_tool(name) => (ToolKind::Picture, None),
        name if is_team_tool(name) => (ToolKind::Team, None),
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

/// The Hub's own tool that `name` is, as Claude names an MCP tool: `mcp__<server>__<tool>`, here
/// `mcp__alweice-hub__render_html` (from [`SERVER_NAME`]).
fn hub_tool(name: &str) -> Option<&str> {
    name.strip_prefix("mcp__")?
        .strip_prefix(SERVER_NAME)?
        .strip_prefix("__")
}

/// Whether `name` is the Hub's own picture tool ([`RENDER_HTML`]). The Hub's own rule (ADR-24-3):
/// its card shows the picture; the SDK has no tool cards.
fn is_picture_tool(name: &str) -> bool {
    hub_tool(name) == Some(RENDER_HTML)
}

/// Whether `name` is one of the Hub's tools for teams. The Hub's own rule too.
fn is_team_tool(name: &str) -> bool {
    hub_tool(name).is_some_and(|tool| TEAM_TOOLS.contains(&tool))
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

/// The to-do change of a call to `name` with its raw `input` (never the cut `input` text, whose
/// JSON may be cut short). The Hub's own rule; the SDK has none.
///
/// | Tool | `op` | Items |
/// | :--- | :--- | :--- |
/// | `TodoWrite` | `replace` | each of `todos`: `content` as the text, its `status`, no id |
/// | `TaskUpdate` | `update` | one: `taskId`, `subject` as the text, `status` (each `null` if absent) |
/// | `TaskUpdate` with `status` `deleted` | `remove` | one: `taskId` alone |
/// | `TaskGet`, `TaskList` | `read` | none |
/// | `TaskCreate` (its id is only in its result: [`todos_of_result`]), any other | — | — |
///
/// `None` as well when a field is missing or of the wrong type, or a status is not one of
/// `pending`, `in_progress`, `completed` (or `deleted` for `TaskUpdate`).
fn todos_of_call(name: &str, input: &Value) -> Option<ToolTodos> {
    match name {
        "TodoWrite" => {
            let items = input
                .get("todos")?
                .as_array()?
                .iter()
                .map(|todo| {
                    Some(TodoEntry {
                        id: None,
                        text: Some(str_field(todo, "content")?.to_string()),
                        status: Some(todo_status(str_field(todo, "status")?)?),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(ToolTodos {
                op: TodoOp::Replace,
                items,
            })
        }
        "TaskUpdate" => {
            let id = Some(str_field(input, "taskId")?.to_string());
            let (op, status) = match input.get("status") {
                None => (TodoOp::Update, None),
                Some(status) => match status.as_str()? {
                    "deleted" => (TodoOp::Remove, None),
                    status => (TodoOp::Update, Some(todo_status(status)?)),
                },
            };
            let text = match op {
                TodoOp::Remove => None,
                _ => str_field(input, "subject").map(str::to_string),
            };
            Some(ToolTodos {
                op,
                items: vec![TodoEntry { id, text, status }],
            })
        }
        "TaskGet" | "TaskList" => Some(ToolTodos {
            op: TodoOp::Read,
            items: Vec::new(),
        }),
        _ => None,
    }
}

/// The to-do change the structured result (`tool_use_result`) of a call to `name` says: for
/// `TaskCreate`, the task made, from its `task` with a string `id` and `subject`. `None` for any
/// other tool (`TaskGet`'s result has a `task` too, an existing one: going by the shape alone
/// would add it again), an unknown tool, or any other shape (a string, `null`, a list, a
/// missing field). The Hub's own rule; the SDK has none.
fn todos_of_result(name: Option<&str>, result: Option<&Value>) -> Option<ToolTodos> {
    if name != Some("TaskCreate") {
        return None;
    }
    let task = result?.get("task")?;
    Some(ToolTodos {
        op: TodoOp::Add,
        items: vec![TodoEntry {
            id: Some(str_field(task, "id")?.to_string()),
            text: Some(str_field(task, "subject")?.to_string()),
            status: Some(TodoStatus::Pending),
        }],
    })
}

/// The status named `name`; `None` for any other.
fn todo_status(name: &str) -> Option<TodoStatus> {
    match name {
        "pending" => Some(TodoStatus::Pending),
        "in_progress" => Some(TodoStatus::InProgress),
        "completed" => Some(TodoStatus::Completed),
        _ => None,
    }
}

/// The `tool_call` of a `tool_use` block with `id`, `name` and `input`: the title
/// ([`tool_title`]), kind and target ([`kind_of`]), the diff ([`diff_of`]), the to-do change
/// ([`todos_of_call`], from the raw input, so cutting the input text never touches it), and the
/// input's JSON when there is no diff (the diff shows the same text). Cut to the limits. A call
/// to the picture tool ([`is_picture_tool`]; the Hub's own rule, ADR-24-3) is a picture card:
/// its title and target are the picture's ([`picture_card`], from `input`) and it has the
/// picture's `path` and `title`. One to a tool for teams has the title, target and input of
/// [`team_card`].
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
    let team = hub_tool(name).and_then(|tool| team_card(tool, input, &mut cutter));
    let (title, target, input_text, picture) = if let Some((tool, input_text)) = team {
        (tool.clone(), Some(tool), Some(input_text), None)
    } else if is_picture_tool(name) {
        let (title, picture) = picture_card(input);
        let input_text = cutter.input(input_text);
        (
            title.clone(),
            Some(title),
            input_text,
            Some(Box::new(picture)),
        )
    } else {
        let input_text = cutter.input(input_text);
        (
            tool_title(name, input),
            target_of(name, input),
            input_text,
            None,
        )
    };
    SessionEvent::ToolCall {
        tool_call_id: id.to_string(),
        title,
        kind: Some(kind),
        target,
        input: input_text,
        diff,
        todos: todos_of_call(name, input),
        picture,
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
/// output ([`output_of`]) cut to the limit, and the to-do change ([`todos_of_result`]) of
/// `structured`, the structured result when the caller can tell it is this block's, read by
/// `name`, the tool of the call it answers (`None` when that call was not seen). `None`
/// without a `tool_use_id`. When `name` is the picture tool ([`is_picture_tool`]; the Hub's own
/// rule, ADR-24-3) its kind is `picture`, and it has the picture it showed when it succeeded
/// with the tool's sentence ([`shown_picture`], read before the output is cut). Its title and
/// target stay `None`: the result does not have the call's input, and the call's stay. A
/// tool for teams ([`is_team_tool`]) keeps its kind the same way.
pub(super) fn tool_result_event(
    block: &Value,
    name: Option<&str>,
    structured: Option<&Value>,
) -> Option<SessionEvent> {
    let id = str_field(block, "tool_use_id")?;
    let ok = !truthy(block.get("is_error"));
    let full_output = output_of(block.get("content"));
    let (kind, picture) = if name.is_some_and(is_picture_tool) {
        let shown = shown_picture(ok, full_output.as_deref());
        (Some(ToolKind::Picture), shown.map(Box::new))
    } else if name.is_some_and(is_team_tool) {
        (Some(ToolKind::Team), None)
    } else {
        (None, None)
    };
    let mut cutter = Cutter::new();
    let output = cutter.output(full_output);
    Some(SessionEvent::ToolResult {
        tool_call_id: id.to_string(),
        ok,
        output,
        diff: None,
        title: None,
        kind,
        target: None,
        todos: todos_of_result(name, structured),
        picture,
        truncated: cutter.truncated(),
    })
}
