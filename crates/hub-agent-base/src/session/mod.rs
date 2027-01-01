use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::AgentEnv;
use crate::quota::{ExtraUsage, QuotaWindow};

pub mod command;
mod fold;
mod live;
mod mail;
mod process;
mod prompt;
mod request;
mod tool;

pub use command::HubCommand;
pub use fold::{Folder, fold};
pub use live::{
    AgentMcpSpec, ContextPart, ContextParts, ContextReply, ListReply, LiveSession, PluginSwitches,
    Reply, StartSpec, Variables, WordsFrom,
};
pub use mail::{
    HubEvent, HubNews, LeftHow, Mail, MailFrom, MailKind, Report, ReportState, end_of_reply,
    is_from_hub, may_hold_mail, split_mail, split_notes, title_as_written, with_notes,
};
pub use process::{ExitInfo, LineOrExit, StdioProcess};
pub use prompt::{
    MAX_PICTURES, PICTURE_TITLE, Picture, Prompt, ends_with_file, may_hold_file,
    picture_media_type, split_pictures, starts_with_file, starts_with_picture,
    title_without_attachments, with_pictures,
};
pub use request::{
    Answer, AnsweredBy, BadAnswer, Choice, OptionRole, Question, REPLIED, Request, RequestKind,
    RequestOption, RequestOutcome, TurnEnd,
};
pub use tool::{
    Cutter, MAX_INPUT_BYTES, MAX_NEW_TEXT_BYTES, MAX_OLD_TEXT_BYTES, MAX_OUTPUT_BYTES, PictureCall,
    PictureShown, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind, ToolPicture, ToolTodos,
    input_json, picture_card, shown_picture, target_text, team_card, truncate,
};

#[cfg(any(test, feature = "fake"))]
pub mod script;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
    Text {
        message_id: String,
        delta: String,
    },
    Thinking {
        message_id: String,
        delta: String,
    },
    ToolCall {
        tool_call_id: String,
        title: String,
        #[serde(default)]
        kind: Option<ToolKind>,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        input: Option<String>,
        #[serde(default)]
        diff: Option<ToolDiff>,
        #[serde(default)]
        todos: Option<ToolTodos>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Box<PictureCall>>,
        #[serde(default)]
        truncated: bool,
    },
    ToolResult {
        tool_call_id: String,
        ok: bool,
        #[serde(default)]
        output: Option<String>,
        #[serde(default)]
        diff: Option<ToolDiff>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        kind: Option<ToolKind>,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        todos: Option<ToolTodos>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Box<PictureShown>>,
        #[serde(default)]
        truncated: bool,
    },
    Ready {
        agent_session_id: String,
        models: Vec<Choice>,
        model: Option<String>,
        modes: Vec<Choice>,
        mode: Option<String>,
        efforts: Vec<Choice>,
        effort: Option<String>,
    },
    History {
        items: Vec<Item>,
    },
    TurnStarted {},
    Request(Request),
    RequestClosed {
        request_id: String,
        outcome: RequestOutcome,
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<AnsweredBy>,
    },
    TurnEnded(TurnEnd),
    PromptTaken {
        prompt_id: String,
        mid_turn: bool,
    },
    PromptDropped {
        prompt_id: String,
        reason: Option<String>,
    },
    PromptDeferred {
        prompt_id: String,
    },
    CompactStarted {
        trigger: Trigger,
    },
    CompactEnded {
        ok: bool,
    },
    ModelChanged {
        model: String,
    },
    ModeChanged {
        mode: String,
    },
    EffortChanged {
        efforts: Vec<Choice>,
        effort: Option<String>,
    },
    Usage {
        used: u64,
        size: u64,
    },
    Quota {
        windows: Vec<QuotaWindow>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra: Option<ExtraUsage>,
    },
    Background {
        items: Vec<BackgroundItem>,
    },
    ReplyArrived {},
    Settled {},
    Title {
        title: String,
        #[serde(default)]
        by_user: bool,
    },
    Exited {
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Manual,
    Auto,
    Hub,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionState {
    Pending,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundKind {
    Subagent,
    Shell,
    Monitor,
    Scheduled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundItem {
    pub id: String,
    pub kind: BackgroundKind,
    pub description: String,
    pub started_at: Option<i64>,
    #[serde(default)]
    pub stoppable: bool,
}

impl SessionEvent {
    pub fn plain_tool_call(tool_call_id: impl Into<String>, title: impl Into<String>) -> Self {
        SessionEvent::ToolCall {
            tool_call_id: tool_call_id.into(),
            title: title.into(),
            kind: None,
            target: None,
            input: None,
            diff: None,
            todos: None,
            picture: None,
            truncated: false,
        }
    }

    pub fn plain_tool_result(tool_call_id: impl Into<String>, ok: bool) -> Self {
        SessionEvent::ToolResult {
            tool_call_id: tool_call_id.into(),
            ok,
            output: None,
            diff: None,
            title: None,
            kind: None,
            target: None,
            todos: None,
            picture: None,
            truncated: false,
        }
    }
}

impl Item {
    pub fn plain_tool(
        title: impl Into<String>,
        ok: Option<bool>,
        tool_call_id: Option<String>,
    ) -> Self {
        Item::Tool {
            title: title.into(),
            ok,
            tool_call_id,
            kind: None,
            target: None,
            input: None,
            output: None,
            diff: None,
            todos: None,
            picture: None,
            truncated: false,
        }
    }
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Item {
    User {
        text: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        sent: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mid_turn: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mail: Option<Mail>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<Mail>,
    },
    Assistant {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    Thinking {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    Tool {
        title: String,
        ok: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        #[serde(default)]
        kind: Option<ToolKind>,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        input: Option<String>,
        #[serde(default)]
        output: Option<String>,
        #[serde(default)]
        diff: Option<ToolDiff>,
        #[serde(default)]
        todos: Option<ToolTodos>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Box<ToolPicture>>,
        #[serde(default)]
        truncated: bool,
    },
    Request {
        kind: RequestKind,
        title: String,
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<AnsweredBy>,
    },
    Notice {
        text: String,
    },
    Compaction {
        trigger: Trigger,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<CompactionState>,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct AgentCtx<'a> {
    pub env: &'a AgentEnv,
    pub dir: Option<&'a Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub items: Vec<Item>,
    pub title: Option<String>,
    pub title_by_user: bool,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingSession {
    pub agent_session_id: String,
    pub title: String,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    CliNotFound,
    Spawn(String),
    Protocol(String),
    HistoryMissing,
    Rejected(String),
    Exited,
    Io(String),
    Plugins(String),
    Variables(String),
}

impl fmt::Display for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriverError::CliNotFound => f.write_str("the agent's CLI was not found"),
            DriverError::Spawn(why) => write!(f, "cannot start the agent's CLI: {why}"),
            DriverError::Protocol(why) => write!(f, "unexpected answer from the agent: {why}"),
            DriverError::HistoryMissing => f.write_str("the session has no record"),
            DriverError::Rejected(why) => write!(f, "the agent refused: {why}"),
            DriverError::Exited => f.write_str("the agent's CLI has exited"),
            DriverError::Io(why) => write!(f, "couldn't write the agent's record: {why}"),
            DriverError::Plugins(why) => write!(f, "couldn't apply the project's plugins: {why}"),
            DriverError::Variables(why) => {
                write!(f, "couldn't read the agent's variables: {why}")
            }
        }
    }
}

impl std::error::Error for DriverError {}

pub fn valid_session_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

#[async_trait::async_trait]
pub trait SessionDriver: Send + Sync {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError>;

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError>;

    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        let _ = (ctx, spec);
        Err(not_supported())
    }

    async fn rename(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
        title: &str,
    ) -> Result<Renamed, DriverError> {
        let _ = (ctx, agent_session_id, cwd, title);
        Ok(Renamed::NotSupported)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renamed {
    Done,
    NotSupported,
}

pub fn not_supported() -> DriverError {
    DriverError::Protocol("sessions are not supported for this agent yet".to_string())
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

pub static UNSUPPORTED: Unsupported = Unsupported;

#[async_trait::async_trait]
impl SessionDriver for Unsupported {
    async fn history(
        &self,
        _ctx: AgentCtx<'_>,
        _agent_session_id: &str,
        _cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        Err(not_supported())
    }

    async fn list_existing(
        &self,
        _ctx: AgentCtx<'_>,
        _cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        Err(not_supported())
    }
}
