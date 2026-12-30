//! Sessions: what every adapter shares to read an agent's sessions and to talk with the agent in
//! a live one. The types an adapter turns its CLI's records and output into ([`SessionEvent`],
//! [`Item`], [`Transcript`], [`ExistingSession`]), what a live session asks and how it is
//! answered ([`Request`], [`Answer`]), and the check every session id passes before it is used
//! in a path or sent to an agent ([`valid_session_id`]).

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
pub use live::{AgentMcpSpec, ListReply, LiveSession, PluginSwitches, Reply, StartSpec, Variables};
pub use mail::{
    LeftHow, Mail, MailFrom, MailKind, Report, ReportState, end_of_reply, is_from_hub,
    may_hold_mail, split_mail, split_notes, title_as_written, with_notes,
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

/// Something that happened in a session, as an adapter reports it. JSON:
/// `{"type":"text","data":{"messageId":"m3","delta":"..."}}`; a variant without fields still has
/// `"data":{}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
    /// A piece of the assistant's text; the pieces of one message are joined in order.
    Text {
        message_id: String,
        delta: String,
    },
    /// A piece of the agent's thinking while a turn runs:
    /// `{"type":"thinking","data":{"messageId":"m3","delta":"Let me check the config first."}}`.
    /// `message_id` is the id of the message it belongs to, made the same way as a text's. An
    /// adapter never sends an empty `delta` (thinking the agent hides is not sent), so a thinking
    /// item always has text. Only a live session sends it; history has no thinking.
    Thinking {
        message_id: String,
        delta: String,
    },
    /// A tool card appears. `title` is a verb and what it acts on (`Read src/main.rs`), made by
    /// the adapter. The details (DESIGN-07 I1) other than `picture` are always written, `null`
    /// when unknown (an older script without them reads as `null` and `false`):
    /// `{"type":"tool_call","data":{"toolCallId":"t1","title":"Edit src/main.rs","kind":"edit","target":"src/main.rs","input":null,"diff":{"path":"src/main.rs","oldText":"fn a() {}\n","newText":"fn b() {}\n"},"todos":null,"truncated":false}}`.
    /// `input` is the tool's input as JSON, `null` when there is a diff (it shows the same
    /// text); `todos` is the to-do change of a to-do tool ([`ToolTodos`]), `null` for any other
    /// tool or when it cannot be read; `truncated` is whether a detail was cut to its limit.
    /// `picture` is the picture the Hub's own picture tool shows ([`PictureCall`]); unlike the
    /// other details it is left out of the JSON for any other tool (only a picture card has it):
    /// `"kind":"picture","title":"Pinia vs composable","picture":{"path":"C:\\d\\flow.html","title":"Pinia vs composable"}`.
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
    /// The tool card's call succeeded or failed, with its output (the details other than
    /// `picture` are always written):
    /// `{"type":"tool_result","data":{"toolCallId":"t2","ok":true,"output":"test result: ok. 12 passed","diff":null,"title":null,"kind":null,"target":null,"todos":null,"truncated":false}}`.
    /// `diff`, `title`, `kind`, `target` and `todos` are not `null` only when they replace the
    /// call's.
    /// `picture` is the picture a picture card's result showed ([`PictureShown`]); left out of the
    /// JSON when there is none (any other tool, or a result that showed no picture):
    /// `"ok":true,"output":"Shown in the conversation as picture 3b9e….","picture":{"id":"3b9e…"}`.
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
    /// A live session has started (after [`SessionEvent::History`] when it was resumed). The
    /// lists are empty when the agent cannot switch; `model`, `mode` and `effort` are `null` when
    /// unknown. `efforts` are the ones the model in use takes: none when it has no effort, and
    /// `effort` is then `null` too.
    Ready {
        agent_session_id: String,
        models: Vec<Choice>,
        model: Option<String>,
        modes: Vec<Choice>,
        mode: Option<String>,
        efforts: Vec<Choice>,
        effort: Option<String>,
    },
    /// The content before a resumed session went on; once, only when resuming.
    History {
        items: Vec<Item>,
    },
    /// A turn started: on a prompt the Hub sent, or one the agent started itself. A struct
    /// variant, so its JSON has `"data":{}`.
    TurnStarted {},
    /// The agent waits for an answer.
    Request(Request),
    /// A request ended: answered (with the label of the answer), or cancelled (`label` is
    /// `null`). `by` is `"lead"` when the lead of the session's team answered; left out of the JSON
    /// when it was the user or is not known.
    RequestClosed {
        request_id: String,
        outcome: RequestOutcome,
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<AnsweredBy>,
    },
    /// The agent finished with a prompt.
    TurnEnded(TurnEnd),
    /// The agent read a prompt it was given with [`LiveSession::add_prompt`]:
    /// `{"type":"prompt_taken","data":{"promptId":"p3","midTurn":true}}`. Before the first output
    /// the agent makes after reading it. `mid_turn` is `false` when the prompt started a new
    /// turn; that turn's `turn_started` is then before this. Adds no item: the text is with the
    /// caller, which adds it with [`Folder::push_prompt`].
    PromptTaken {
        prompt_id: String,
        mid_turn: bool,
    },
    /// The agent will never read this prompt:
    /// `{"type":"prompt_dropped","data":{"promptId":"p3","reason":null}}`. `reason` is `null`
    /// when an interrupt dropped it, else why the agent did not take it. Adds no item.
    PromptDropped {
        prompt_id: String,
        reason: Option<String>,
    },
    /// The turn or the process ended before the agent read this prompt, and it cannot be taken
    /// back; the agent reads it with the next `prompt`, and its `prompt_taken` comes then:
    /// `{"type":"prompt_deferred","data":{"promptId":"p3"}}`. Adds no item.
    PromptDeferred {
        prompt_id: String,
    },
    /// The agent started to compact the conversation:
    /// `{"type":"compact_started","data":{"trigger":"manual"}}`. Inside a turn; a turn may have
    /// one manual compaction or one or more automatic ones. An instruction is not in it (it is
    /// in the text of the `/compact …` user message).
    CompactStarted {
        trigger: Trigger,
    },
    /// The compaction started last ended: `{"type":"compact_ended","data":{"ok":true}}`
    /// (`false`: it did not succeed). Always after the `compact_started` of the same turn.
    CompactEnded {
        ok: bool,
    },
    ModelChanged {
        model: String,
    },
    ModeChanged {
        mode: String,
    },
    /// The efforts to pick from and the one in use, both as in [`SessionEvent::Ready`]: another
    /// model changes the two together.
    /// `{"type":"effort_changed","data":{"efforts":[{"id":"high","name":"High"}],"effort":"high"}}`.
    EffortChanged {
        efforts: Vec<Choice>,
        effort: Option<String>,
    },
    /// How much context the session uses, as the agent reported it last: `used` tokens of
    /// `size`. `{"type":"usage","data":{"used":46210,"size":200000}}`. Adds no item; an adapter
    /// never sends a `size` of 0. Only a live session sends it; history has no usage.
    Usage {
        used: u64,
        size: u64,
    },
    /// The account's quota windows, as the agent reported them:
    /// `{"type":"quota","data":{"windows":[{"id":"5h","label":"5h","usedBp":1500,"resetsAt":1796979600}]}}`
    /// (see [`QuotaWindow`]), with `extra` ([`ExtraUsage`]) when the agent tells. Adds no item;
    /// `windows` is empty only when extra usage is being used. Only a live session sends it, when
    /// the agent reports its account's quota during a turn.
    Quota {
        windows: Vec<QuotaWindow>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra: Option<ExtraUsage>,
    },
    /// The work still running in the background, all of it, replacing the list sent before (an
    /// empty list: none): `{"type":"background","data":{"items":[…]}}` (see [`BackgroundItem`]).
    /// Adds no item; in the order the adapter gives. Only a live session sends it.
    Background {
        items: Vec<BackgroundItem>,
    },
    /// A reply the agent sent by itself while no turn ran has been sent in full; its text came
    /// as `text` events. `{"type":"reply_arrived","data":{}}`. Adds no item.
    ReplyArrived {},
    /// The agent's title for the session:
    /// `{"type":"title","data":{"title":"PRD-30 調查","byUser":true}}`. `by_user` is whether the
    /// agent's record shows the user gave this name themselves (a rename), not the agent; `false`
    /// when the agent cannot tell, and when it is missing from the JSON.
    Title {
        title: String,
        #[serde(default)]
        by_user: bool,
    },
    /// The CLI ended; `reason` (from [`ExitInfo::reason`]) is `null` when it exited with 0.
    /// Always the last event of a live session.
    Exited {
        reason: Option<String>,
    },
}

/// Who started a compaction. JSON: `"manual"` (a `/compact` sent from the Hub or typed in the
/// terminal), `"auto"` (the agent did it by itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Manual,
    Auto,
}

/// How a compaction item stands when it has not succeeded. JSON: `"pending"` (not ended yet),
/// `"failed"` (did not succeed, or was stopped).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionState {
    Pending,
    Failed,
}

/// What kind of background work an item is (PRD-19 decision 5). JSON: `"subagent"`,
/// `"shell"`, `"monitor"`, `"scheduled"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundKind {
    Subagent,
    Shell,
    Monitor,
    Scheduled,
}

/// One piece of work still running in the background of a live session:
/// `{"id":"br20o1b8d","kind":"shell","description":"Wait 30 seconds then print done","startedAt":1796973435030,"stoppable":true}`.
/// `description` may be empty; `startedAt` is unix milliseconds, `null` when unknown;
/// `stoppable`: the adapter can stop this piece of work (`LiveSession::stop_task`); `false` when
/// missing.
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
    /// A tool call with its title alone: every detail `null`.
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

    /// A tool result with `ok` alone: every detail `null`.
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
    /// A tool item with its title, result and id alone: every detail `null`.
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

/// One entry of a conversation, shown in order. JSON:
/// `{"type":"assistant","text":"...","messageId":"m3"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Item {
    User {
        text: String,
        /// `false` when the prompt never reached the agent (shown as not sent); only a live
        /// session has such items. Left out of the JSON when `true`.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        sent: bool,
        /// The agent read it while a turn ran, so it belongs to that turn:
        /// `{"type":"user","text":"Use plan B","midTurn":true}`. Left out of the JSON when
        /// `false`.
        #[serde(default, skip_serializing_if = "is_false")]
        mid_turn: bool,
        /// The ids of the pictures sent with it, in order:
        /// `{"type":"user","text":"What is this?","pictures":["9f86….png"]}`. Left out of the
        /// JSON when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<String>,
        /// Set when another session sent it, not the user; `text` is then the mail's own text:
        /// `{"type":"user","text":"Done?","mail":{"from":{…},"text":"Done?"}}`. Left out of the
        /// JSON when `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mail: Option<Mail>,
        /// The mails kept for it, which the agent got before it (`with_notes`), in order:
        /// `{"type":"user","text":"How is it going?","notes":[{"kind":"report",…}]}`. Left out of
        /// the JSON when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<Mail>,
    },
    Assistant {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    /// The agent's thinking, the pieces in a row joined (see [`Folder`]); only a live session
    /// has such items: `{"type":"thinking","text":"Let me check…","messageId":"m3"}`.
    /// `message_id` is the one of the last piece joined, left out of the JSON when `None`.
    Thinking {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    /// A tool card: its call and its result folded together (see [`Folder`]). The details other
    /// than `picture` are always written, `null` or `false` when unknown:
    /// `{"type":"tool","title":"Run cargo test","ok":true,"toolCallId":"t2","kind":"execute","target":"cargo test","input":"{\n  \"command\": \"cargo test\"\n}","output":"test result: ok. 12 passed","diff":null,"todos":null,"truncated":false}`.
    /// `todos` is the call's, or the result's when it had one (see [`Folder`]). `picture` is the
    /// picture of a picture card ([`ToolPicture`]); unlike the other details it is left out of
    /// the JSON for any other tool:
    /// `"kind":"picture","picture":{"id":"3b9e…","path":"C:\\d\\flow.html","title":"Pinia vs composable"}`.
    Tool {
        title: String,
        /// `None` when the call never got a result (the session was cut off); written as
        /// `null`, not left out.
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
    /// A request that ended. `label` is the answer's label; `null` (written, not left out) when
    /// it was cancelled. `by` as in [`SessionEvent::RequestClosed`].
    Request {
        kind: RequestKind,
        title: String,
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<AnsweredBy>,
    },
    /// Something that happened to the conversation, such as `Interrupted.`:
    /// `{"type":"notice","text":"Interrupted."}`.
    Notice { text: String },
    /// A compaction of the conversation, where it happened (see [`Folder`]):
    /// `{"type":"compaction","trigger":"manual","state":"pending"}` while it runs,
    /// `{"type":"compaction","trigger":"manual","state":"failed"}` when it did not succeed or
    /// was stopped, `{"type":"compaction","trigger":"auto"}` (no `state`) when it succeeded. It
    /// changes in place and is never removed: items are only ever added, since the web app keys
    /// items by their index.
    Compaction {
        trigger: Trigger,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<CompactionState>,
    },
}

/// Where an agent's CLI runs: the home folder and PATH, and the account's folder.
#[derive(Debug, Clone, Copy)]
pub struct AgentCtx<'a> {
    pub env: &'a AgentEnv,
    /// The account's folder; `None` for the kind's default folder.
    pub dir: Option<&'a Path>,
}

/// A finished session's content, with the title and last change its record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub items: Vec<Item>,
    /// `None` when the record has none.
    pub title: Option<String>,
    /// Whether the record shows `title` is a name the user gave themselves (a rename), not one
    /// the agent made or the first prompt; `false` when it cannot tell or there is no title.
    pub title_by_user: bool,
    /// Unix seconds; `None` when the record has none.
    pub updated_at: Option<i64>,
}

/// A session the agent already has. JSON:
/// `{"agentSessionId":"8f1c...","title":"Refactor main.rs","updatedAt":1765180800}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingSession {
    /// The agent's own id for it.
    pub agent_session_id: String,
    /// Empty when the agent gives none.
    pub title: String,
    /// Unix seconds; `null` when unknown.
    pub updated_at: Option<i64>,
}

/// Why a session driver could not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    /// The agent's CLI is not on PATH.
    CliNotFound,
    /// The CLI could not be started, or ended before it answered.
    Spawn(String),
    /// The CLI said something the adapter does not understand.
    Protocol(String),
    /// There is no record of the session.
    HistoryMissing,
    /// The agent refused, for example a mode that cannot be used.
    Rejected(String),
    /// The CLI has exited.
    Exited,
    /// Writing the agent's own record failed; the text of the I/O error.
    Io(String),
    /// A plugin turned off for the project cannot be kept off: which one and why, on one line.
    Plugins(String),
    /// The variables the user gives the agent could not be read; why, without any of them.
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

/// Whether `id` is a UUID: 36 characters, `-` at the 9th, 14th, 19th and 24th, ASCII hex digits
/// (either case) everywhere else. Nothing is trimmed. An id that fails this must not be used in
/// a path or sent to an agent.
pub fn valid_session_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// How an adapter reads its agent's sessions and starts live ones. Each [`crate::AgentKind`]
/// returns one.
///
/// Callers bound each call with a timeout and drop the future when it runs out, so a driver
/// keeps no timer of its own and must leave nothing running when dropped (a CLI it started is
/// killed with everything it started). A request from the agent that
/// the adapter does not know is answered with an error at once, never ignored; notifications
/// and fields it does not know are skipped.
#[async_trait::async_trait]
pub trait SessionDriver: Send + Sync {
    /// A finished session's content, with the title and last change its record holds.
    /// `Err(DriverError::HistoryMissing)` when there is no record of it.
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError>;

    /// The account's sessions in `cwd` (exactly that folder, once normalized), without
    /// sub-agents' or sub-conversations'. In no particular order.
    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError>;

    /// Starts a new session, or goes on with `spec.resume`. A resumed session's first event is
    /// a [`SessionEvent::History`] (its content so far), then [`SessionEvent::Ready`]; a new
    /// one starts with `Ready`. [`not_supported`] for an agent whose adapter cannot do it yet.
    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        let _ = (ctx, spec);
        Err(not_supported())
    }

    /// Writes `title` as the user's own name of the session into the agent's own record, the
    /// way the agent's public rename does. `Ok(Renamed::NotSupported)` when the agent has no
    /// public way to do it; the default.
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

/// What [`SessionDriver::rename`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renamed {
    /// The name is written in the agent's record.
    Done,
    /// The agent has no public way to rename a session; nothing was touched.
    NotSupported,
}

/// The error of an agent whose adapter cannot read sessions yet.
pub fn not_supported() -> DriverError {
    DriverError::Protocol("sessions are not supported for this agent yet".to_string())
}

/// The driver of an agent whose adapter cannot read sessions yet: every call is
/// [`not_supported`], `start` included; `rename` is [`Renamed::NotSupported`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

/// The one [`Unsupported`] driver adapters return.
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
