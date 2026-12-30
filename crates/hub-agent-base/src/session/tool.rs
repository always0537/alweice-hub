//! The details of a tool card (DESIGN-07 I1) that every adapter fills the same way: the fixed
//! set of tool kinds, the diff of a file a tool changes, what a card says the tool acts on, and
//! the size limits that inputs, outputs and diffs are cut to.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a tool does, from a fixed set the web app picks its icon and verb by (never by the kind
/// of agent). JSON: `"read"`, `"web_search"`, ...
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Read,
    Edit,
    Write,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    SwitchMode,
    WebSearch,
    Skill,
    Agent,
    Todos,
    /// The Hub's own picture tool (`agent_mcp::RENDER_HTML`): the card shows the picture.
    Picture,
    /// One of the Hub's tools for teams (`agent_mcp::TEAM_TOOLS`): the target is its name.
    Team,
    Other,
}

impl ToolKind {
    /// The kind whose JSON name is `name` (`"switch_mode"`); [`ToolKind::Other`] for a name not
    /// in the set.
    pub fn from_name(name: &str) -> ToolKind {
        serde_json::from_value(Value::String(name.to_string())).unwrap_or(ToolKind::Other)
    }
}

/// A file a tool changes, before and after. JSON:
/// `{"path":"src/main.rs","oldText":"fn a() {}\n","newText":"fn b() {}\n"}`; `oldText` is
/// `null` for a new file. The line-by-line diff is the web app's to work out (ADR-07-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDiff {
    pub path: String,
    pub old_text: Option<String>,
    pub new_text: String,
}

/// The picture a picture tool's call shows, from its input. JSON:
/// `{"path":"C:\\d\\flow.html","title":"Pinia vs composable"}`. `path` is the HTML file the
/// agent gave (`""` when it gave none); `title` is the picture's title as the agent gave it,
/// `null` (written, not left out) when it gave none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureCall {
    pub path: String,
    pub title: Option<String>,
}

/// The picture a picture tool's result says it showed (ADR-24-3), when the result's text is the
/// tool's sentence (`agent_mcp::parse_picture_shown`). JSON:
/// `{"id":"3b9e6c1d2a4f40b8a1c3e5f7091b2d4e"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureShown {
    pub id: String,
}

/// The picture of a tool card, its call and its result folded together. JSON:
/// `{"id":"3b9e6c1d2a4f40b8a1c3e5f7091b2d4e","path":"C:\\d\\flow.html","title":"Pinia vs composable"}`.
/// `path` and `title` are the call's ([`PictureCall`]); `id` is the result's ([`PictureShown`]),
/// `null` (written, not left out) when there is no result yet or it showed no picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPicture {
    pub id: Option<String>,
    pub path: String,
    pub title: Option<String>,
}

/// The most bytes (UTF-8) of a tool's input the Hub keeps.
pub const MAX_INPUT_BYTES: usize = 8192;
/// The most bytes of a tool's output the Hub keeps.
pub const MAX_OUTPUT_BYTES: usize = 32768;
/// The most bytes of a diff's text before the change the Hub keeps.
pub const MAX_OLD_TEXT_BYTES: usize = 32768;
/// The most bytes of a diff's text after the change the Hub keeps.
pub const MAX_NEW_TEXT_BYTES: usize = 32768;

/// The most characters of what a tool card says the tool acts on.
const MAX_TARGET_CHARS: usize = 200;

/// `text` cut to at most `max` bytes, at the start of the character that would cross the
/// limit (so it stays valid UTF-8), and whether anything was cut.
pub fn truncate(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    (text[..text.floor_char_boundary(max)].to_string(), true)
}

/// Cuts the details of one event to the limits, and remembers whether anything was cut: the
/// event's `truncated`.
#[derive(Debug, Default)]
pub struct Cutter {
    truncated: bool,
}

impl Cutter {
    pub fn new() -> Cutter {
        Cutter::default()
    }

    fn cut(&mut self, text: &str, max: usize) -> String {
        let (kept, cut) = truncate(text, max);
        self.truncated |= cut;
        kept
    }

    /// A tool's input, cut to [`MAX_INPUT_BYTES`].
    pub fn input(&mut self, input: Option<String>) -> Option<String> {
        input.map(|text| self.cut(&text, MAX_INPUT_BYTES))
    }

    /// `input` as JSON ([`input_json`]; `{}` when there is none) of at most [`MAX_INPUT_BYTES`],
    /// with its longest texts cut when it is longer.
    fn whole_json(&mut self, input: &Value) -> String {
        const NOTHING: &str = "{}";
        let json = input_json(input).unwrap_or_else(|| NOTHING.to_string());
        let mut over = json.len().saturating_sub(MAX_INPUT_BYTES);
        if over == 0 {
            return json;
        }
        self.truncated = true;
        let mut input = input.clone();
        let mut texts = Vec::new();
        collect_texts(&mut input, &mut texts);
        texts.sort_by_key(|text| std::cmp::Reverse(json_len(text)));
        for text in texts {
            let whole = json_len(text);
            cut_to_json_len(text, whole.saturating_sub(over));
            over = over.saturating_sub(whole - json_len(text));
            if over == 0 {
                return input_json(&input).unwrap_or_default();
            }
        }
        NOTHING.to_string()
    }

    /// A tool's output, cut to [`MAX_OUTPUT_BYTES`].
    pub fn output(&mut self, output: Option<String>) -> Option<String> {
        output.map(|text| self.cut(&text, MAX_OUTPUT_BYTES))
    }

    /// A diff, each side cut to its limit.
    pub fn diff(&mut self, diff: Option<ToolDiff>) -> Option<ToolDiff> {
        diff.map(|diff| ToolDiff {
            old_text: diff
                .old_text
                .map(|text| self.cut(&text, MAX_OLD_TEXT_BYTES)),
            new_text: self.cut(&diff.new_text, MAX_NEW_TEXT_BYTES),
            path: diff.path,
        })
    }

    /// Whether anything was cut.
    pub fn truncated(&self) -> bool {
        self.truncated
    }
}

fn collect_texts<'a>(value: &'a mut Value, texts: &mut Vec<&'a mut String>) {
    match value {
        Value::String(text) => texts.push(text),
        Value::Array(values) => values.iter_mut().for_each(|v| collect_texts(v, texts)),
        Value::Object(fields) => fields.values_mut().for_each(|v| collect_texts(v, texts)),
        _ => {}
    }
}

/// How many bytes `c` takes inside a JSON string.
fn json_char_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    }
}

fn json_len(text: &str) -> usize {
    text.chars().map(json_char_len).sum()
}

/// Cuts the end of `text` so that it takes at most `max` bytes inside a JSON string.
fn cut_to_json_len(text: &mut String, max: usize) {
    let mut len = 0;
    let end = text.char_indices().find(|(_, c)| {
        len += json_char_len(*c);
        len > max
    });
    if let Some((end, _)) = end {
        text.truncate(end);
    }
}

/// What a tool card says the tool acts on, from one value: up to the first `\n` (without a
/// trailing `\r`), at most 200 characters, no ellipsis. `None` when nothing is left.
pub fn target_text(value: &str) -> Option<String> {
    let line = value.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let cut: String = line.chars().take(MAX_TARGET_CHARS).collect();
    (!cut.is_empty()).then_some(cut)
}

/// The card title and the picture of a call to the Hub's picture tool
/// (`agent_mcp::RENDER_HTML`), from the tool's arguments (`{"path":…,"title":…}`), the same for
/// every adapter. The card title (also what the card says it acts on) is the `title` argument
/// ([`target_text`]); without one, the file name of `path` (the part after the last `/` or `\`,
/// on any system); without that, the tool's name. The picture's `path` is the `path` argument
/// (`""` when it is missing or not a string: the card still is a picture card, which the tool
/// fails), its `title` the `title` argument as it is (`None` when missing or empty).
pub fn picture_card(arguments: &Value) -> (String, PictureCall) {
    let title = arguments
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty());
    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let file_name = path.split(['/', '\\']).rfind(|part| !part.is_empty());
    let card_title = title
        .and_then(target_text)
        .or_else(|| file_name.and_then(target_text))
        .unwrap_or_else(|| crate::agent_mcp::RENDER_HTML.to_string());
    let picture = PictureCall {
        path: path.to_string(),
        title: title.map(str::to_string),
    };
    (card_title, picture)
}

/// The target, which is the title too, and the input of the card of a call to the Hub's `tool` with
/// `arguments`, the same for every adapter; `None` when it is not a tool for teams
/// (`agent_mcp::TEAM_TOOLS`). The web app reads the input, so it is always whole JSON: too long, the
/// longest texts in it are cut, not the JSON.
pub fn team_card(tool: &str, arguments: &Value, cutter: &mut Cutter) -> Option<(String, String)> {
    crate::agent_mcp::TEAM_TOOLS
        .contains(&tool)
        .then(|| (tool.to_string(), cutter.whole_json(arguments)))
}

/// The picture a picture tool's result showed: its id when the call succeeded and `output`
/// (before it is cut to its limit) is the tool's sentence (`agent_mcp::parse_picture_shown`);
/// `None` otherwise.
pub fn shown_picture(ok: bool, output: Option<&str>) -> Option<PictureShown> {
    let id = crate::agent_mcp::parse_picture_shown(output.filter(|_| ok)?)?;
    Some(PictureShown { id: id.to_string() })
}

/// A tool's input as the card shows it: its JSON, indented by 2 (keys in alphabetical order).
/// `None` when there is none (`null`).
pub fn input_json(input: &Value) -> Option<String> {
    if input.is_null() {
        return None;
    }
    serde_json::to_string_pretty(input).ok()
}

/// The to-do list a to-do tool reads or changes (DESIGN-11 I1), made by the adapter from the
/// tool's raw input or structured result. JSON:
/// `{"op":"replace","items":[{"id":null,"text":"Write the tests","status":"in_progress"}]}`;
/// `{"op":"add","items":[{"id":"3","text":"Answer","status":"pending"}]}`;
/// `{"op":"update","items":[{"id":"1","text":null,"status":"completed"}]}`;
/// `{"op":"remove","items":[{"id":"1","text":null,"status":null}]}`;
/// `{"op":"read","items":[]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolTodos {
    pub op: TodoOp,
    pub items: Vec<TodoEntry>,
}

/// What a to-do tool does to the list. JSON: `"replace"` (the whole list), `"add"`, `"update"`
/// (only the fields given), `"remove"`, `"read"` (nothing changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoOp {
    Replace,
    Add,
    Update,
    Remove,
    Read,
}

/// One entry of a to-do change. Each field is `null` (written, not left out) when the tool
/// does not give it: `id` for a list without ids, `text` and `status` when they do not change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoEntry {
    pub id: Option<String>,
    pub text: Option<String>,
    pub status: Option<TodoStatus>,
}

/// Where a to-do is. JSON: `"pending"`, `"in_progress"`, `"completed"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}
