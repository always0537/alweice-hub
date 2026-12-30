use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    Picture,
    Team,
    Other,
}

impl ToolKind {
    pub fn from_name(name: &str) -> ToolKind {
        serde_json::from_value(Value::String(name.to_string())).unwrap_or(ToolKind::Other)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDiff {
    pub path: String,
    pub old_text: Option<String>,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureCall {
    pub path: String,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureShown {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPicture {
    pub id: Option<String>,
    pub path: String,
    pub title: Option<String>,
}

pub const MAX_INPUT_BYTES: usize = 8192;
pub const MAX_OUTPUT_BYTES: usize = 32768;
pub const MAX_OLD_TEXT_BYTES: usize = 32768;
pub const MAX_NEW_TEXT_BYTES: usize = 32768;

const MAX_TARGET_CHARS: usize = 200;

pub fn truncate(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    (text[..text.floor_char_boundary(max)].to_string(), true)
}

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

    pub fn input(&mut self, input: Option<String>) -> Option<String> {
        input.map(|text| self.cut(&text, MAX_INPUT_BYTES))
    }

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

    pub fn output(&mut self, output: Option<String>) -> Option<String> {
        output.map(|text| self.cut(&text, MAX_OUTPUT_BYTES))
    }

    pub fn diff(&mut self, diff: Option<ToolDiff>) -> Option<ToolDiff> {
        diff.map(|diff| ToolDiff {
            old_text: diff
                .old_text
                .map(|text| self.cut(&text, MAX_OLD_TEXT_BYTES)),
            new_text: self.cut(&diff.new_text, MAX_NEW_TEXT_BYTES),
            path: diff.path,
        })
    }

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

pub fn target_text(value: &str) -> Option<String> {
    let line = value.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let cut: String = line.chars().take(MAX_TARGET_CHARS).collect();
    (!cut.is_empty()).then_some(cut)
}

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

pub fn team_card(tool: &str, arguments: &Value, cutter: &mut Cutter) -> Option<(String, String)> {
    crate::agent_mcp::TEAM_TOOLS
        .contains(&tool)
        .then(|| (tool.to_string(), cutter.whole_json(arguments)))
}

pub fn shown_picture(ok: bool, output: Option<&str>) -> Option<PictureShown> {
    let id = crate::agent_mcp::parse_picture_shown(output.filter(|_| ok)?)?;
    Some(PictureShown { id: id.to_string() })
}

pub fn input_json(input: &Value) -> Option<String> {
    if input.is_null() {
        return None;
    }
    serde_json::to_string_pretty(input).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolTodos {
    pub op: TodoOp,
    pub items: Vec<TodoEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoOp {
    Replace,
    Add,
    Update,
    Remove,
    Read,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoEntry {
    pub id: Option<String>,
    pub text: Option<String>,
    pub status: Option<TodoStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}
