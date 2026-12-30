//! Codex's items (`item/started`, `item/completed`) as tool cards. Messages, reasoning, plans
//! and compaction are not cards; the conversation readers show them their own way. Neither is
//! the end of a subagent. A kind of item this does not know is still a card, named by its type,
//! with the item as its input.

use std::path::Path;

use hub_agent_base::adapters::relative::relative_to;
use hub_agent_base::agent_mcp::{RENDER_HTML, SERVER_NAME};
use hub_agent_base::session::{
    Cutter, PictureCall, SessionEvent, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind,
    ToolTodos, input_json, picture_card, shown_picture, target_text, team_card,
};
use serde_json::Value;

/// Item types that are not tool cards.
const NOT_CARDS: &[&str] = &[
    "userMessage",
    "agentMessage",
    "reasoning",
    "contextCompaction",
    "usageLimitExceeded",
    "plan",
];

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The item's type, when it is a card.
fn card_type(item: &Value) -> Option<&str> {
    str_field(item, "type").filter(|t| !NOT_CARDS.contains(t) && !is_subagent_end(item, t))
}

/// Whether the item says that a subagent has ended. It has an id of its own, so it would be a
/// second card beside the one that started the subagent.
fn is_subagent_end(item: &Value, item_type: &str) -> bool {
    item_type == "subAgentActivity" && str_field(item, "kind") == Some("completed")
}

/// `path` relative to `cwd`; the path as it is when it is not inside `cwd`.
fn shown_path(path: &str, cwd: &str) -> String {
    relative_to(path, cwd).unwrap_or_else(|| path.to_string())
}

/// What a card's call says before details are cut.
struct Card {
    kind: ToolKind,
    title: String,
    target: Option<String>,
    input: Option<String>,
    diff: Option<ToolDiff>,
    picture: Option<PictureCall>,
    /// Whether making the card already cut its input.
    truncated: bool,
}

impl Card {
    fn new(kind: ToolKind, title: String, target: Option<String>) -> Card {
        Card {
            kind,
            title,
            target,
            input: None,
            diff: None,
            picture: None,
            truncated: false,
        }
    }
}

/// The Hub's own tool the `mcpToolCall` is of. Codex reports the server and tool by the names Hub
/// registered them under.
fn hub_tool(item: &Value) -> Option<&str> {
    str_field(item, "tool").filter(|_| str_field(item, "server") == Some(SERVER_NAME))
}

fn is_picture_tool(item: &Value) -> bool {
    hub_tool(item) == Some(RENDER_HTML)
}

/// The card of a call to one of the Hub's tools for teams ([`team_card`]).
fn team_tool_card(item: &Value) -> Option<Card> {
    let mut cutter = Cutter::new();
    let arguments = item.get("arguments").unwrap_or(&Value::Null);
    let (tool, input) = team_card(hub_tool(item)?, arguments, &mut cutter)?;
    let mut card = Card::new(ToolKind::Team, tool.clone(), Some(tool));
    card.input = Some(input);
    card.truncated = cutter.truncated();
    Some(card)
}

/// The command a `commandExecution` ran as the model wrote it: `command` is the whole line
/// Codex ran, wrapped in a shell call.
fn command_of(item: &Value) -> &str {
    item.get("commandActions")
        .and_then(|actions| actions.get(0))
        .and_then(|action| str_field(action, "command"))
        .or_else(|| str_field(item, "command"))
        .unwrap_or_default()
}

/// One entry of a `fileChange`'s `changes`.
struct Change<'a> {
    path: &'a str,
    kind: &'a str,
    move_path: Option<&'a str>,
    diff: &'a str,
}

fn changes_of(item: &Value) -> Vec<Change<'_>> {
    item.get("changes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|change| {
            let kind = change.get("kind");
            Change {
                path: str_field(change, "path").unwrap_or_default(),
                kind: kind.and_then(|k| str_field(k, "type")).unwrap_or_default(),
                move_path: kind.and_then(|k| str_field(k, "move_path")),
                diff: str_field(change, "diff").unwrap_or_default(),
            }
        })
        .collect()
}

/// The two sides of an update's unified diff. Codex gives hunks without file headers.
fn split_hunks(diff: &str) -> (String, String) {
    let mut old = String::new();
    let mut new = String::new();
    let mut lines: Vec<&str> = diff.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    for line in lines {
        if line.starts_with("@@") {
            continue;
        }
        let Some(first) = line.chars().next() else {
            continue;
        };
        let text = &line[first.len_utf8()..];
        let (to_old, to_new) = match first {
            ' ' => (true, true),
            '-' => (true, false),
            '+' => (false, true),
            _ => continue,
        };
        if to_old {
            old.push_str(text);
            old.push('\n');
        }
        if to_new {
            new.push_str(text);
            new.push('\n');
        }
    }
    (old, new)
}

/// The diff of one change. For an added file Codex's `diff` is the whole content, for a
/// deleted one the content it had; a move without a content change has no hunk, only a
/// `Moved to:` note.
fn diff_of(change: &Change) -> Option<ToolDiff> {
    let (old_text, new_text) = match change.kind {
        "add" => (None, change.diff.to_string()),
        "delete" => (Some(change.diff.to_string()), String::new()),
        _ => {
            let has_hunk = change.diff.split('\n').any(|l| l.starts_with("@@"));
            if change.move_path.is_some() && !has_hunk {
                return None;
            }
            let (old, new) = split_hunks(change.diff);
            (Some(old), new)
        }
    };
    Some(ToolDiff {
        path: change.path.to_string(),
        old_text,
        new_text,
    })
}

fn file_change_card(item: &Value, cwd: &str) -> Card {
    let changes = changes_of(item);
    let first = changes.first();
    let target = first.and_then(|c| target_text(&shown_path(c.path, cwd)));
    let (kind, title) = match (changes.as_slice(), first) {
        ([_], Some(c)) => {
            let path = shown_path(c.path, cwd);
            match (c.kind, c.move_path) {
                ("delete", _) => (ToolKind::Delete, format!("Delete {path}")),
                (_, Some(to)) => (
                    ToolKind::Move,
                    format!("Move {path} → {}", shown_path(to, cwd)),
                ),
                _ => (ToolKind::Edit, format!("Edit {path}")),
            }
        }
        _ => (ToolKind::Edit, format!("Edit {} files", changes.len())),
    };
    let mut card = Card::new(kind, title, target);
    card.diff = first.and_then(diff_of);
    if changes.len() > 1 {
        let rest: Vec<String> = changes[1..]
            .iter()
            .map(|c| shown_path(c.path, cwd))
            .collect();
        card.input = Some(rest.join("\n"));
    }
    card
}

/// The card of an item of a type this does not know (or a known type in a shape it does not
/// know): named by its type, the whole item but its id as the input.
fn other_card(item: &Value, item_type: &str) -> Card {
    let mut rest = item.clone();
    if let Some(obj) = rest.as_object_mut() {
        obj.remove("id");
    }
    let mut card = Card::new(ToolKind::Other, item_type.to_string(), None);
    card.input = input_json(&rest);
    card
}

fn search_card(query: &str) -> Card {
    Card::new(
        ToolKind::WebSearch,
        format!("Search {query}"),
        target_text(query),
    )
}

fn card_of(item: &Value, item_type: &str, cwd: &str) -> Card {
    match item_type {
        "commandExecution" => {
            let command = command_of(item);
            let mut card = Card::new(
                ToolKind::Execute,
                format!("Run {command}"),
                target_text(command),
            );
            card.input = Some(command.to_string());
            card
        }
        "fileChange" => file_change_card(item, cwd),
        "mcpToolCall" if is_picture_tool(item) => {
            let (title, picture) = picture_card(&item["arguments"]);
            let mut card = Card::new(ToolKind::Picture, title.clone(), Some(title));
            card.picture = Some(picture);
            card
        }
        "mcpToolCall" => {
            if let Some(card) = team_tool_card(item) {
                return card;
            }
            let server = str_field(item, "server").unwrap_or_default();
            let tool = str_field(item, "tool").unwrap_or_default();
            let mut card = Card::new(
                ToolKind::Other,
                format!("{server}: {tool}"),
                target_text(tool),
            );
            card.input = item.get("arguments").and_then(input_json);
            card
        }
        "webSearch" => search_card(str_field(item, "query").unwrap_or_default()),
        "subAgentActivity" if str_field(item, "kind") == Some("started") => {
            let path = str_field(item, "agentPath").unwrap_or_default();
            Card::new(
                ToolKind::Agent,
                format!("Start subagent {path}"),
                target_text(path),
            )
        }
        "collabAgentToolCall" if str_field(item, "tool") == Some("wait") => {
            Card::new(ToolKind::Agent, "Wait for subagents".to_string(), None)
        }
        _ => other_card(item, item_type),
    }
}

/// The card a Codex item starts; `None` for an item that is not a card. The card's id is the
/// item's; paths are shown relative to `cwd` when they are inside it.
pub(super) fn tool_call(item: &Value, cwd: &Path) -> Option<SessionEvent> {
    let item_type = card_type(item)?;
    let id = str_field(item, "id").unwrap_or_default();
    let card = card_of(item, item_type, &cwd.to_string_lossy());
    let mut cutter = Cutter::new();
    Some(SessionEvent::ToolCall {
        tool_call_id: id.to_string(),
        title: card.title,
        kind: Some(card.kind),
        target: card.target,
        input: cutter.input(card.input),
        diff: cutter.diff(card.diff),
        todos: None,
        picture: card.picture.map(Box::new),
        truncated: card.truncated || cutter.truncated(),
    })
}

/// The output of a finished item, before it is cut.
fn output_of(item: &Value, item_type: &str) -> Option<String> {
    match item_type {
        "commandExecution" => str_field(item, "aggregatedOutput").map(str::to_string),
        "mcpToolCall" => {
            let texts: Vec<&str> = item
                .get("result")
                .and_then(|r| r.get("content"))
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .filter(|block| str_field(block, "type") == Some("text"))
                .filter_map(|block| str_field(block, "text"))
                .collect();
            if texts.is_empty() {
                item.get("error")
                    .and_then(|e| str_field(e, "message"))
                    .map(str::to_string)
            } else {
                Some(texts.join("\n"))
            }
        }
        _ => None,
    }
}

/// The result of the card a finished Codex item ends; `None` for an item that is not a card.
/// Only the outcome, output and picture: the call already carried the rest. A web search is the
/// exception: Codex gives its `query` only once it ends, so the result names the card.
pub(super) fn tool_result(item: &Value, _cwd: &Path) -> Option<SessionEvent> {
    let item_type = card_type(item)?;
    let id = str_field(item, "id").unwrap_or_default();
    let status = str_field(item, "status");
    let ok = match item_type {
        "commandExecution" => {
            status == Some("completed") && item.get("exitCode").and_then(Value::as_i64) == Some(0)
        }
        // An item without a status (a web search, a subagent starting) is done once it ends.
        _ => item.get("status").is_none() || status == Some("completed"),
    };
    let output = output_of(item, item_type);
    let picture = if item_type == "mcpToolCall" && is_picture_tool(item) {
        shown_picture(ok, output.as_deref()).map(Box::new)
    } else {
        None
    };
    let (title, target) = match str_field(item, "query") {
        Some(query) if item_type == "webSearch" && !query.is_empty() => {
            let card = search_card(query);
            (Some(card.title), card.target)
        }
        _ => (None, None),
    };
    let mut cutter = Cutter::new();
    Some(SessionEvent::ToolResult {
        tool_call_id: id.to_string(),
        ok,
        output: cutter.output(output),
        diff: None,
        title,
        kind: None,
        target,
        todos: None,
        picture,
        truncated: cutter.truncated(),
    })
}

/// A whole to-do list (each step and its status) as a to-do card's content. Both spellings of
/// "in progress" are taken; a status not known is left out.
pub(super) fn todos(steps: &[(String, String)]) -> ToolTodos {
    ToolTodos {
        op: TodoOp::Replace,
        items: steps
            .iter()
            .map(|(step, status)| TodoEntry {
                id: None,
                text: Some(step.clone()),
                status: match status.as_str() {
                    "pending" => Some(TodoStatus::Pending),
                    "inProgress" | "in_progress" => Some(TodoStatus::InProgress),
                    "completed" => Some(TodoStatus::Completed),
                    _ => None,
                },
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
