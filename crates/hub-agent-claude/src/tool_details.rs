use hub_agent_base::agent_mcp::{RENDER_HTML, SERVER_NAME, TEAM_TOOLS};
use hub_agent_base::session::{
    Cutter, SessionEvent, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind, ToolTodos, input_json,
    picture_card, shown_picture, target_text, team_card,
};
use serde_json::Value;

use super::tool_title::{first_string_field, tool_title};
use super::transcript::truthy;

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

fn hub_tool(name: &str) -> Option<&str> {
    name.strip_prefix("mcp__")?
        .strip_prefix(SERVER_NAME)?
        .strip_prefix("__")
}

fn is_picture_tool(name: &str) -> bool {
    hub_tool(name) == Some(RENDER_HTML)
}

fn is_team_tool(name: &str) -> bool {
    hub_tool(name).is_some_and(|tool| TEAM_TOOLS.contains(&tool))
}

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

/// `TaskGet`'s result has a `task` too, an existing one: by the shape alone it would be added
/// again.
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

fn todo_status(name: &str) -> Option<TodoStatus> {
    match name {
        "pending" => Some(TodoStatus::Pending),
        "in_progress" => Some(TodoStatus::InProgress),
        "completed" => Some(TodoStatus::Completed),
        _ => None,
    }
}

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
