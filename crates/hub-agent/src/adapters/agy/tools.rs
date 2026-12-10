//! agy's tool calls as tool cards (DESIGN-07 I1): the kind, what the tool acts on, its input,
//! output and diff, from ACP's `tool_call` and `tool_call_update`. The Hub's own rule; ACP has
//! no tool cards.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use crate::session::{Cutter, SessionEvent, ToolDiff, ToolKind, input_json, target_text};

/// What is known of a tool call that has not ended, from its `tool_call` and the
/// `tool_call_update`s after it; each update replaces what it carries.
#[derive(Debug, Default)]
struct Call {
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
}

impl Call {
    /// Takes what `update` carries besides `title` and `kind`: `locations`, `rawInput`, the
    /// output and the diff.
    fn take(&mut self, update: &Value) {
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
    pub(super) fn call(&mut self, id: &str, update: &Value) -> Vec<SessionEvent> {
        let mut call = Call {
            title: Some(str_field(update, "title").unwrap_or_default().to_string()),
            kind: Some(str_field(update, "kind").map_or(ToolKind::Other, ToolKind::from_name)),
            ..Call::default()
        };
        call.take(update);
        let input = match call.diff {
            Some(_) => None,
            None => call.raw_input.as_ref().and_then(input_json),
        };
        let mut cutter = Cutter::new();
        let event = SessionEvent::ToolCall {
            tool_call_id: id.to_string(),
            title: call.title.clone().unwrap_or_default(),
            kind: call.kind,
            target: target_of(&call, &self.cwd),
            input: cutter.input(input),
            diff: cutter.diff(call.diff.clone()),
            todos: None,
            truncated: cutter.truncated(),
        };
        call.sent_diff = call.diff.clone();
        self.calls.insert(id.to_string(), call);
        let mut events = vec![event];
        events.extend(self.end(id, update));
        events
    }

    /// A `tool_call_update`: what it carries replaces what is known of the call; no event
    /// until it carries a final `status`, then the `tool_result`.
    pub(super) fn update(&mut self, id: &str, update: &Value) -> Vec<SessionEvent> {
        let call = self.calls.entry(id.to_string()).or_default();
        if let Some(title) = str_field(update, "title") {
            call.title = Some(title.to_string());
        }
        if let Some(kind) = str_field(update, "kind") {
            call.kind = Some(ToolKind::from_name(kind));
        }
        call.take(update);
        self.end(id, update).into_iter().collect()
    }

    /// When `update` has a final `status` (`completed`, `failed`): the call's `tool_result`,
    /// with its output, the latest title, kind and target (always, DESIGN-07 K12), and its diff
    /// when the `tool_call` did not carry that one. The call is then forgotten.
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
        let mut cutter = Cutter::new();
        Some(SessionEvent::ToolResult {
            tool_call_id: id.to_string(),
            ok,
            output: cutter.output(call.output.clone()),
            diff: cutter.diff(diff),
            target: target_of(&call, &self.cwd),
            title: call.title,
            kind: call.kind,
            todos: None,
            truncated: cutter.truncated(),
        })
    }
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

/// The segments of a path, `\` and `/` alike (agy mixes them within one call).
fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/'])
        .filter(|s| !s.is_empty() && *s != ".")
}

/// Whether two segments are the same; a drive (`C:`) in either case.
fn same_segment(a: &str, b: &str) -> bool {
    a == b || (a.ends_with(':') && a.eq_ignore_ascii_case(b))
}

/// `path` relative to the folder `cwd`, joined with `/`, when it is inside it; `None`
/// otherwise (and for `cwd` itself).
pub(super) fn relative_to(path: &str, cwd: &str) -> Option<String> {
    let mut rest = segments(path);
    let mut base = segments(cwd).peekable();
    base.peek()?;
    for segment in base {
        if !same_segment(rest.next()?, segment) {
            return None;
        }
    }
    let rest: Vec<&str> = rest.collect();
    (!rest.is_empty()).then(|| rest.join("/"))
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
