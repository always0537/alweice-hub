//! agy's tool calls as tool cards (DESIGN-07 I1): the kind, what the tool acts on, its input,
//! output and diff, from ACP's `tool_call` and `tool_call_update`. The Hub's own rule; ACP has
//! no tool cards. An `update_steps` call is agy's to-do list: it becomes a to-do update (kind
//! `todos`, the whole list), as Claude's `TodoWrite` does (ADR-12-4).
//! A call to the Hub's own picture tool ([`picture_arguments`]) becomes a picture card (kind
//! `picture`, ADR-24-3): its title is the picture's, and its result carries the picture it showed.
//! One to a tool for teams becomes a card of kind `team` ([`team_card`]).

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

pub(super) use hub_agent_base::adapters::relative::relative_to;
use hub_agent_base::agent_mcp::{RENDER_HTML, SERVER_NAME, TEAM_TOOLS};
use hub_agent_base::session::{
    Cutter, SessionEvent, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind, ToolTodos, input_json,
    picture_card, shown_picture, target_text, team_card,
};

/// What is known of a tool call that has not ended, from its `tool_call` and the
/// `tool_call_update`s after it; each update replaces what it carries.
#[derive(Debug, Default)]
struct Call {
    /// The latest `name` (agy's own name of the tool, such as `call_mcp_tool`).
    name: Option<String>,
    title: Option<String>,
    kind: Option<ToolKind>,
    /// The latest `locations`.
    locations: Option<Value>,
    /// The latest `rawInput`.
    raw_input: Option<Value>,
    output: Option<String>,
    diff: Option<ToolDiff>,
    /// The diff the `tool_call` event carried, so the result does not send it again.
    sent_diff: Option<ToolDiff>,
    /// Whether the `tool_call` became a to-do update ([`todos_of_steps`]): its kind stays
    /// `todos` whatever the updates after it say.
    todos: bool,
}

impl Call {
    /// Takes what `update` carries besides `title` and `kind`: `name`, `locations`, `rawInput`,
    /// the output and the diff.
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

/// The tool calls of one session that have not ended, by id, and the working folder their
/// paths are shown relative to.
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

    /// A `tool_call`: a `tool_call` event with its title (empty when it has none), kind
    /// (`other` when it has none or one not in the set), target, diff, and input when there
    /// is no diff; then, when it carries a final `status` itself (a replay), its `tool_result`.
    /// An `update_steps` call with steps is a to-do update instead: kind `todos` and the whole
    /// list ([`todos_of_steps`]). A call to the picture tool ([`picture_arguments`]) is a
    /// picture card instead: kind `picture`, its title and target the picture's
    /// ([`picture_card`], not agy's `MCP Tool render_html`), and the picture's `path` and
    /// `title`. One to a tool for teams has the title, target and input of [`team_card`].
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

    /// A `tool_call_update`: what it carries replaces what is known of the call, except the
    /// kind of a to-do update (agy's updates of `update_steps` say `other`) and of a picture
    /// or team card (they say `execute`); no event until it carries a final `status`, then the
    /// `tool_result`.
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

    /// When `update` has a final `status` (`completed`, `failed`): the call's `tool_result`,
    /// with its output, the latest title, kind and target (always, DESIGN-07 K12), and its diff
    /// when the `tool_call` did not carry that one. The call is then forgotten. A to-do
    /// update's result keeps the kind `todos` and carries no list: the call's list stays. A
    /// picture card's result has the kind `picture` and the same title and target as its call
    /// (from the latest `rawInput`, not agy's title), and the picture it showed when it
    /// succeeded with the tool's sentence ([`shown_picture`], read before the output is cut). A
    /// team card's result has the title, kind and target of its call.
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

/// The Hub's own tool a call is of, and its arguments: agy's `call_mcp_tool` whose `rawInput` names
/// the Hub's server ([`SERVER_NAME`]) and the tool; the arguments are `rawInput.Arguments` (`null`
/// when missing). `None` for any other call.
///
/// The Hub's own rule (ADR-24-3): agy 1.5.27 reports every MCP tool as `call_mcp_tool`.
fn hub_call(call: &Call) -> Option<(&str, &Value)> {
    let raw_input = call.raw_input.as_ref()?;
    let is_hub = call.name.as_deref() == Some("call_mcp_tool")
        && str_field(raw_input, "ServerName") == Some(SERVER_NAME);
    let tool = str_field(raw_input, "ToolName").filter(|_| is_hub)?;
    Some((tool, raw_input.get("Arguments").unwrap_or(&Value::Null)))
}

/// The arguments of a call to the Hub's own picture tool ([`RENDER_HTML`]).
fn picture_arguments(call: &Call) -> Option<&Value> {
    hub_call(call)
        .filter(|(tool, _)| *tool == RENDER_HTML)
        .map(|(_, arguments)| arguments)
}

/// The name of the tool for teams a call is of.
fn team_tool(call: &Call) -> Option<&str> {
    hub_call(call)
        .map(|(tool, _)| tool)
        .filter(|tool| TEAM_TOOLS.contains(tool))
}

/// The to-do list an `update_steps` call carries, as the whole list (`replace`): each of
/// `args.steps` in order, its `title` trimmed as the text, its `status` (`pending`,
/// `in_progress`, `done` or `completed`), no id. A step that is not an object, has a blank or
/// non-string `title`, or another status is left out. `None` for any other tool, when
/// `args.steps` is not an array, or when no step is left (an empty list would read as
/// "Created 0 tasks").
///
/// The Hub's own rule (ADR-12-4): agy 1.5.27 reports its to-do list as the update_steps tool.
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

/// What a call acts on, each value shown by [`target_text`]: the path of its first location
/// (relative to `cwd` when it is under it), else the first of its input's `CommandLine`,
/// `command`, `Path` and `path`, else its title.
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

/// The output an update carries: the text blocks of its `content` joined with `\n`, else its
/// `rawOutput.output`. `None` when it carries neither.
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

/// The first `diff` block of an update's `content` (`{path, oldText?, newText}`), its path as
/// it is. `None` when there is none, or it lacks `path` or `newText`.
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
