use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

pub(super) use hub_agent_base::adapters::relative::relative_to;
use hub_agent_base::agent_mcp::{RENDER_HTML, SERVER_NAME, TEAM_TOOLS};
use hub_agent_base::session::{
    Cutter, SessionEvent, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind, ToolTodos, input_json,
    picture_card, shown_picture, target_text, team_card,
};

#[derive(Debug, Default)]
struct Call {
    name: Option<String>,
    title: Option<String>,
    kind: Option<ToolKind>,
    locations: Option<Value>,
    raw_input: Option<Value>,
    output: Option<String>,
    diff: Option<ToolDiff>,
    sent_diff: Option<ToolDiff>,
    todos: bool,
}

impl Call {
    fn take(&mut self, update: &Value) {
        if let Some(name) = str_field(update, "name") {
            self.name = Some(name.to_string());
        }
        if let Some(locations) = update.get("locations").filter(|v| !v.is_null()) {
            self.locations = Some(locations.clone());
        }
        if let Some(raw_input) = update.get("rawInput").filter(|v| !v.is_null()) {
            self.raw_input = Some(raw_input.clone());
        }
        if let Some(output) = output_of(update) {
            self.output = Some(output);
        }
        if let Some(diff) = diff_of(update) {
            self.diff = Some(diff);
        }
    }
}

pub(super) struct Tools {
    cwd: String,
    calls: HashMap<String, Call>,
}

impl Tools {
    pub(super) fn new(cwd: &Path) -> Tools {
        Tools {
            cwd: cwd.to_string_lossy().into_owned(),
            calls: HashMap::new(),
        }
    }

    pub(super) fn call(&mut self, id: &str, update: &Value) -> Vec<SessionEvent> {
        let todos = todos_of_steps(update);
        let kind = match todos {
            Some(_) => ToolKind::Todos,
            None => str_field(update, "kind").map_or(ToolKind::Other, ToolKind::from_name),
        };
        let mut call = Call {
            title: Some(str_field(update, "title").unwrap_or_default().to_string()),
            kind: Some(kind),
            todos: todos.is_some(),
            ..Call::default()
        };
        call.take(update);
        let input = match call.diff {
            Some(_) => None,
            None => call.raw_input.as_ref().and_then(input_json),
        };
        let mut cutter = Cutter::new();
        let team = hub_call(&call).and_then(|(tool, args)| team_card(tool, args, &mut cutter));
        let (title, target, input, picture) = if let Some((tool, input)) = team {
            call.kind = Some(ToolKind::Team);
            (tool.clone(), Some(tool), Some(input), None)
        } else if let Some(arguments) = picture_arguments(&call) {
            let (title, picture) = picture_card(arguments);
            call.kind = Some(ToolKind::Picture);
            let input = cutter.input(input);
            (title.clone(), Some(title), input, Some(Box::new(picture)))
        } else {
            let title = call.title.clone().unwrap_or_default();
            let input = cutter.input(input);
            (title, target_of(&call, &self.cwd), input, None)
        };
        let event = SessionEvent::ToolCall {
            tool_call_id: id.to_string(),
            title,
            kind: call.kind,
            target,
            input,
            diff: cutter.diff(call.diff.clone()),
            todos,
            picture,
            truncated: cutter.truncated(),
        };
        call.sent_diff = call.diff.clone();
        self.calls.insert(id.to_string(), call);
        let mut events = vec![event];
        events.extend(self.end(id, update));
        events
    }

    /// agy's updates of `update_steps` say the kind `other`, those of MCP tools `execute`.
    pub(super) fn update(&mut self, id: &str, update: &Value) -> Vec<SessionEvent> {
        let call = self.calls.entry(id.to_string()).or_default();
        if let Some(title) = str_field(update, "title") {
            call.title = Some(title.to_string());
        }
        if let Some(kind) = str_field(update, "kind").filter(|_| !call.todos) {
            call.kind = Some(ToolKind::from_name(kind));
        }
        call.take(update);
        if picture_arguments(call).is_some() {
            call.kind = Some(ToolKind::Picture);
        } else if team_tool(call).is_some() {
            call.kind = Some(ToolKind::Team);
        }
        self.end(id, update).into_iter().collect()
    }

    fn end(&mut self, id: &str, update: &Value) -> Option<SessionEvent> {
        let ok = match str_field(update, "status") {
            Some("completed") => true,
            Some("failed") => false,
            _ => return None,
        };
        let call = self.calls.remove(id)?;
        let diff = if call.diff == call.sent_diff {
            None
        } else {
            call.diff.clone()
        };
        let (title, kind, target, picture) = if let Some(arguments) = picture_arguments(&call) {
            let (title, _) = picture_card(arguments);
            let shown = shown_picture(ok, call.output.as_deref());
            (
                Some(title.clone()),
                Some(ToolKind::Picture),
                Some(title),
                shown.map(Box::new),
            )
        } else if let Some(tool) = team_tool(&call) {
            let tool = Some(tool.to_string());
            (tool.clone(), Some(ToolKind::Team), tool, None)
        } else {
            (
                call.title.clone(),
                call.kind,
                target_of(&call, &self.cwd),
                None,
            )
        };
        let mut cutter = Cutter::new();
        Some(SessionEvent::ToolResult {
            tool_call_id: id.to_string(),
            ok,
            output: cutter.output(call.output),
            diff: cutter.diff(diff),
            target,
            title,
            kind,
            todos: None,
            picture,
            truncated: cutter.truncated(),
        })
    }
}

/// agy 1.5.27 reports every MCP tool as `call_mcp_tool`.
fn hub_call(call: &Call) -> Option<(&str, &Value)> {
    let raw_input = call.raw_input.as_ref()?;
    let is_hub = call.name.as_deref() == Some("call_mcp_tool")
        && str_field(raw_input, "ServerName") == Some(SERVER_NAME);
    let tool = str_field(raw_input, "ToolName").filter(|_| is_hub)?;
    Some((tool, raw_input.get("Arguments").unwrap_or(&Value::Null)))
}

fn picture_arguments(call: &Call) -> Option<&Value> {
    hub_call(call)
        .filter(|(tool, _)| *tool == RENDER_HTML)
        .map(|(_, arguments)| arguments)
}

fn team_tool(call: &Call) -> Option<&str> {
    hub_call(call)
        .map(|(tool, _)| tool)
        .filter(|tool| TEAM_TOOLS.contains(tool))
}

/// agy 1.5.27 reports its to-do list as the `update_steps` tool.
fn todos_of_steps(update: &Value) -> Option<ToolTodos> {
    if str_field(update, "name") != Some("update_steps") {
        return None;
    }
    let items: Vec<TodoEntry> = update
        .get("args")?
        .get("steps")?
        .as_array()?
        .iter()
        .filter_map(|step| {
            let text = str_field(step, "title")?.trim();
            let status = match str_field(step, "status")? {
                "pending" => TodoStatus::Pending,
                "in_progress" => TodoStatus::InProgress,
                "done" | "completed" => TodoStatus::Completed,
                _ => return None,
            };
            (!text.is_empty()).then(|| TodoEntry {
                id: None,
                text: Some(text.to_string()),
                status: Some(status),
            })
        })
        .collect();
    (!items.is_empty()).then_some(ToolTodos {
        op: TodoOp::Replace,
        items,
    })
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn target_of(call: &Call, cwd: &str) -> Option<String> {
    let location = call
        .locations
        .as_ref()
        .and_then(|locations| locations.get(0))
        .and_then(|location| str_field(location, "path"))
        .and_then(|path| target_text(&relative_to(path, cwd).unwrap_or_else(|| path.to_string())));
    location
        .or_else(|| {
            let input = call.raw_input.as_ref()?;
            ["CommandLine", "command", "Path", "path"]
                .iter()
                .find_map(|key| str_field(input, key).and_then(target_text))
        })
        .or_else(|| call.title.as_deref().and_then(target_text))
}

fn output_of(update: &Value) -> Option<String> {
    let texts: Vec<&str> = update
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|item| str_field(item, "type") == Some("content"))
        .filter_map(|item| item.get("content"))
        .filter(|block| str_field(block, "type") == Some("text"))
        .filter_map(|block| str_field(block, "text"))
        .collect();
    if !texts.is_empty() {
        return Some(texts.join("\n"));
    }
    update
        .get("rawOutput")
        .and_then(|raw| str_field(raw, "output"))
        .map(str::to_string)
}

fn diff_of(update: &Value) -> Option<ToolDiff> {
    let block = update
        .get("content")?
        .as_array()?
        .iter()
        .find(|item| str_field(item, "type") == Some("diff"))?;
    Some(ToolDiff {
        path: str_field(block, "path")?.to_string(),
        old_text: str_field(block, "oldText").map(str::to_string),
        new_text: str_field(block, "newText")?.to_string(),
    })
}
