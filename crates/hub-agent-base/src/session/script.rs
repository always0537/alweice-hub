use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{
    AgentCtx, AgentMcpSpec, Answer, Choice, ContextParts, DriverError, ExistingSession, Item,
    LiveSession, PluginSwitches, Prompt, Renamed, SessionDriver, SessionEvent, StartSpec,
    Transcript, WordsFrom,
};

mod live;

#[cfg(test)]
mod tests;

use live::{ScriptLive, Step};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "call",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ScriptCall {
    History {
        agent_session_id: String,
        cwd: PathBuf,
        dir: Option<PathBuf>,
    },
    ListExisting {
        cwd: PathBuf,
        dir: Option<PathBuf>,
    },
    Start {
        cwd: PathBuf,
        resume: Option<String>,
        dir: Option<PathBuf>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_mcp: Option<ScriptMcp>,
        #[serde(skip_serializing_if = "Option::is_none")]
        plugins: Option<Box<ScriptPlugins>>,
    },
    Prompt {
        agent_session_id: String,
        text: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<ScriptPicture>,
    },
    AddPrompt {
        agent_session_id: String,
        prompt_id: String,
        text: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<ScriptPicture>,
    },
    SendNow {
        agent_session_id: String,
        force: bool,
    },
    Command {
        agent_session_id: String,
        name: String,
        args: Option<String>,
    },
    Interrupt {
        agent_session_id: String,
    },
    StopTask {
        agent_session_id: String,
        task_id: String,
    },
    Answer {
        agent_session_id: String,
        request_id: String,
        answer: Answer,
    },
    Refuse {
        agent_session_id: String,
        request_id: String,
        words: String,
        from: WordsFrom,
    },
    SetModel {
        agent_session_id: String,
        model: String,
    },
    SetMode {
        agent_session_id: String,
        mode: String,
    },
    SetEffort {
        agent_session_id: String,
        effort: String,
    },
    Rename {
        agent_session_id: String,
        title: String,
    },
    LiveRename {
        agent_session_id: String,
        title: String,
    },
    LiveListExisting {
        agent_session_id: String,
    },
    ContextParts {
        agent_session_id: String,
    },
    Close {
        agent_session_id: String,
    },
    Kill {
        agent_session_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptPicture {
    pub media_type: &'static str,
    pub base64_len: usize,
}

impl ScriptPicture {
    fn all_of(prompt: &Prompt) -> Vec<ScriptPicture> {
        prompt
            .pictures
            .iter()
            .map(|picture| ScriptPicture {
                media_type: picture.media_type,
                base64_len: picture.base64.len(),
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptMcp {
    pub mcp_url: String,
    pub key: String,
    pub guide_file: PathBuf,
    pub extra_dirs: Vec<PathBuf>,
    pub auto_allow: Vec<String>,
    pub allow_all: bool,
}

impl From<&AgentMcpSpec> for ScriptMcp {
    fn from(spec: &AgentMcpSpec) -> ScriptMcp {
        ScriptMcp {
            mcp_url: spec.mcp_url.clone(),
            key: spec.key.clone(),
            guide_file: spec.guide_file.clone(),
            extra_dirs: spec.extra_dirs.clone(),
            auto_allow: spec.auto_allow.clone(),
            allow_all: spec.allow_all,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptPlugins {
    pub market: String,
    pub hub: String,
    pub folders: PathBuf,
    pub switches: BTreeMap<String, bool>,
}

impl From<&PluginSwitches> for ScriptPlugins {
    fn from(plugins: &PluginSwitches) -> ScriptPlugins {
        ScriptPlugins {
            market: plugins.market.clone(),
            hub: plugins.hub.clone(),
            folders: plugins.folders.clone(),
            switches: plugins.switches.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Recorder {
    calls: Arc<Mutex<Vec<ScriptCall>>>,
}

impl Recorder {
    fn record(&self, call: ScriptCall) {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(call);
    }

    fn read(&self, path: &Path, call: ScriptCall) -> Result<Script, DriverError> {
        self.record(call.clone());
        let script = read_script(path)?;
        append_to_log(script.log.as_deref(), &call);
        Ok(script)
    }

    fn calls(&self) -> Vec<ScriptCall> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[derive(Debug)]
pub struct ScriptDriver {
    script: PathBuf,
    recorder: Recorder,
}

impl ScriptDriver {
    pub fn new(script: PathBuf) -> ScriptDriver {
        ScriptDriver {
            script,
            recorder: Recorder::default(),
        }
    }

    pub fn calls(&self) -> Vec<ScriptCall> {
        self.recorder.calls()
    }

    fn read(&self, call: ScriptCall) -> Result<Script, DriverError> {
        self.recorder.read(&self.script, call)
    }
}

fn append_to_log(log: Option<&Path>, call: &ScriptCall) {
    let Some(log) = log else { return };
    let Ok(mut line) = serde_json::to_string(call) else {
        return;
    };
    line.push('\n');
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

fn read_script(path: &Path) -> Result<Script, DriverError> {
    let bytes = std::fs::read(path).map_err(|e| script_error(&e))?;
    serde_json::from_slice(&bytes).map_err(|e| script_error(&e))
}

fn script_error(why: &dyn std::fmt::Display) -> DriverError {
    DriverError::Protocol(format!("script: {why}"))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Script {
    existing: Vec<ExistingSession>,
    list_error: Option<ScriptError>,
    list_hang: bool,
    history: HashMap<String, serde_json::Value>,
    rename: RenameScript,
    live: LiveScript,
    log: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LiveScript {
    start: StartScript,
    prompts: Vec<RefusingRule>,
    answers: Vec<Rule>,
    commands: Vec<RefusingRule>,
    add_prompts: Vec<AddPromptRule>,
    send_now: SendNowScript,
    force_send_now: SendNowScript,
    interrupt: InterruptScript,
    stop_task: Vec<StopTaskRule>,
    set_model: SwitchScript,
    set_mode: SwitchScript,
    set_effort: SwitchScript,
    rename: LiveRenameScript,
    list_existing: LiveListScript,
    context_parts: ContextScript,
    close: CloseScript,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StartScript {
    delay_ms: u64,
    hang: bool,
    error: Option<ScriptError>,
    agent_session_id: Option<String>,
    models: Vec<Choice>,
    model: Option<String>,
    modes: Vec<Choice>,
    mode: Option<String>,
    efforts: Vec<Choice>,
    effort: Option<String>,
    can_send_now: bool,
    tells_settled: bool,
    events: Vec<ScriptStep>,
}

#[derive(Debug, Deserialize)]
struct Rule {
    #[serde(default, rename = "match")]
    pattern: Option<String>,
    #[serde(default)]
    steps: Vec<ScriptStep>,
}

impl Rule {
    fn matches(&self, text: &str) -> bool {
        self.pattern.as_deref().is_none_or(|p| text.contains(p))
    }
}

fn first_match(rules: Vec<Rule>, text: &str) -> Option<Vec<ScriptStep>> {
    rules
        .into_iter()
        .find(|rule| rule.matches(text))
        .map(|rule| rule.steps)
}

#[derive(Debug, Deserialize)]
struct RefusingRule {
    #[serde(default, rename = "match")]
    pattern: Option<String>,
    #[serde(default)]
    steps: Vec<ScriptStep>,
    #[serde(default)]
    error: Option<ScriptError>,
}

fn first_refusing_match(rules: Vec<RefusingRule>, text: &str) -> Option<RefusingRule> {
    rules
        .into_iter()
        .find(|rule| rule.pattern.as_deref().is_none_or(|p| text.contains(p)))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReadAt {
    #[default]
    Step,
    Turn,
    Never,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AddPromptRule {
    #[serde(rename = "match")]
    pattern: Option<String>,
    error: Option<ScriptError>,
    read: ReadAt,
    turn_delay_ms: u64,
    steps: Vec<ScriptStep>,
}

fn add_prompt_rule(rules: Vec<AddPromptRule>, text: &str) -> AddPromptRule {
    rules
        .into_iter()
        .find(|rule| rule.pattern.as_deref().is_none_or(|p| text.contains(p)))
        .unwrap_or_default()
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SendNowScript {
    reply: ReplyKind,
    message: String,
    delay_ms: u64,
    read: bool,
    steps: Option<Vec<ScriptStep>>,
}

impl Default for SendNowScript {
    fn default() -> SendNowScript {
        SendNowScript {
            reply: ReplyKind::Ok,
            message: String::new(),
            delay_ms: 0,
            read: true,
            steps: None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ScriptStep {
    Delay {
        #[serde(rename = "delayMs")]
        delay_ms: u64,
    },
    Event(Box<SessionEvent>),
}

impl From<ScriptStep> for Step {
    fn from(step: ScriptStep) -> Step {
        match step {
            ScriptStep::Delay { delay_ms } => Step::Delay(Duration::from_millis(delay_ms)),
            ScriptStep::Event(event) => Step::Event(*event),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReplyKind {
    #[default]
    Ok,
    Reject,
    Hang,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SwitchScript {
    reply: ReplyKind,
    message: String,
    delay_ms: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RenameScript {
    result: RenameResult,
    error: Option<ScriptError>,
    hang: bool,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RenameResult {
    Done,
    #[default]
    NotSupported,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LiveRenameScript {
    reply: OptionalReply,
    message: String,
    delay_ms: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LiveListScript {
    reply: OptionalReply,
    message: String,
    delay_ms: u64,
    existing: Vec<ExistingSession>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ContextScript {
    reply: OptionalReply,
    message: String,
    context: Option<ContextParts>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OptionalReply {
    Ok,
    Reject,
    Hang,
    #[default]
    NotSupported,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct InterruptScript {
    reply: ReplyKind,
    message: String,
    delay_ms: u64,
    end_turn: bool,
    unread: OnInterrupt,
    steps: Vec<ScriptStep>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OnInterrupt {
    #[default]
    Drop,
    Defer,
}

impl Default for InterruptScript {
    fn default() -> InterruptScript {
        InterruptScript {
            reply: ReplyKind::Ok,
            message: String::new(),
            delay_ms: 0,
            end_turn: true,
            unread: OnInterrupt::Drop,
            steps: Vec::new(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StopTaskRule {
    #[serde(rename = "match")]
    pattern: Option<String>,
    reply: ReplyKind,
    message: String,
    delay_ms: u64,
    steps: Vec<ScriptStep>,
}

fn stop_task_rule(rules: Vec<StopTaskRule>, task_id: &str) -> StopTaskRule {
    rules
        .into_iter()
        .find(|rule| rule.pattern.as_deref().is_none_or(|p| task_id.contains(p)))
        .unwrap_or_default()
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct CloseScript {
    exit: bool,
    steps: Vec<ScriptStep>,
}

impl Default for CloseScript {
    fn default() -> CloseScript {
        CloseScript {
            exit: true,
            steps: Vec::new(),
        }
    }
}

fn new_session_id() -> String {
    let hex = format!("{:032x}", ulid::Ulid::new().0);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[derive(Debug, Deserialize)]
struct ScriptError {
    kind: String,
    #[serde(default)]
    message: String,
}

impl ScriptError {
    fn to_driver_error(&self) -> DriverError {
        let message = self.message.clone();
        match self.kind.as_str() {
            "history_missing" => DriverError::HistoryMissing,
            "cli_not_found" => DriverError::CliNotFound,
            "spawn" => DriverError::Spawn(message),
            "protocol" => DriverError::Protocol(message),
            "rejected" => DriverError::Rejected(message),
            "exited" => DriverError::Exited,
            "io" => DriverError::Io(message),
            "plugins" => DriverError::Plugins(message),
            other => script_error(&format!("unknown error kind {other:?}")),
        }
    }
}

enum HistoryEntry {
    Hang,
    Error(ScriptError),
    Found(Transcript),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordedHistory {
    items: Vec<Item>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    title_by_user: bool,
    #[serde(default)]
    updated_at: Option<i64>,
}

fn history_entry(value: serde_json::Value) -> Result<HistoryEntry, DriverError> {
    if value.get("hang").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(HistoryEntry::Hang);
    }
    if let Some(error) = value.get("error") {
        let error = ScriptError::deserialize(error).map_err(|e| script_error(&e))?;
        return Ok(HistoryEntry::Error(error));
    }
    let recorded = RecordedHistory::deserialize(value).map_err(|e| script_error(&e))?;
    Ok(HistoryEntry::Found(Transcript {
        items: recorded.items,
        title: recorded.title,
        title_by_user: recorded.title_by_user,
        updated_at: recorded.updated_at,
    }))
}

#[async_trait::async_trait]
impl SessionDriver for ScriptDriver {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        let mut script = self.read(ScriptCall::History {
            agent_session_id: agent_session_id.to_string(),
            cwd: cwd.to_path_buf(),
            dir: ctx.dir.map(Path::to_path_buf),
        })?;
        let Some(value) = script.history.remove(agent_session_id) else {
            return Err(DriverError::HistoryMissing);
        };
        match history_entry(value)? {
            HistoryEntry::Hang => std::future::pending().await,
            HistoryEntry::Error(error) => Err(error.to_driver_error()),
            HistoryEntry::Found(transcript) => Ok(transcript),
        }
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        let script = self.read(ScriptCall::ListExisting {
            cwd: cwd.to_path_buf(),
            dir: ctx.dir.map(Path::to_path_buf),
        })?;
        if script.list_hang {
            return std::future::pending().await;
        }
        if let Some(error) = &script.list_error {
            return Err(error.to_driver_error());
        }
        Ok(script.existing)
    }

    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        let mut script = self.read(ScriptCall::Start {
            cwd: spec.cwd.clone(),
            resume: spec.resume.clone(),
            dir: ctx.dir.map(Path::to_path_buf),
            agent_mcp: spec.agent_mcp.as_ref().map(ScriptMcp::from),
            plugins: spec.plugins.as_ref().map(|p| Box::new(p.into())),
        })?;
        let start = std::mem::take(&mut script.live.start);
        if let Some(error) = &start.error {
            return Err(error.to_driver_error());
        }
        if start.hang {
            return std::future::pending().await;
        }
        if start.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(start.delay_ms)).await;
        }
        let mut steps = VecDeque::new();
        let agent_session_id = match spec.resume {
            Some(id) => {
                let Some(value) = script.history.remove(&id) else {
                    return Err(DriverError::HistoryMissing);
                };
                match history_entry(value)? {
                    HistoryEntry::Hang => return std::future::pending().await,
                    HistoryEntry::Error(error) => return Err(error.to_driver_error()),
                    HistoryEntry::Found(transcript) => {
                        steps.push_back(Step::Event(SessionEvent::History {
                            items: transcript.items,
                        }));
                    }
                }
                id
            }
            None => start.agent_session_id.unwrap_or_else(new_session_id),
        };
        steps.push_back(Step::Event(SessionEvent::Ready {
            agent_session_id: agent_session_id.clone(),
            models: start.models,
            model: start.model,
            modes: start.modes,
            mode: start.mode,
            efforts: start.efforts,
            effort: start.effort,
        }));
        steps.extend(start.events.into_iter().map(Step::from));
        Ok(Box::new(ScriptLive::new(
            self.script.clone(),
            self.recorder.clone(),
            script.log,
            agent_session_id,
            start.can_send_now,
            start.tells_settled,
            steps,
        )))
    }

    async fn rename(
        &self,
        _ctx: AgentCtx<'_>,
        agent_session_id: &str,
        _cwd: &Path,
        title: &str,
    ) -> Result<Renamed, DriverError> {
        let script = self.read(ScriptCall::Rename {
            agent_session_id: agent_session_id.to_string(),
            title: title.to_string(),
        })?;
        let rename = script.rename;
        if rename.hang {
            return std::future::pending().await;
        }
        if let Some(error) = &rename.error {
            return Err(error.to_driver_error());
        }
        Ok(match rename.result {
            RenameResult::Done => Renamed::Done,
            RenameResult::NotSupported => Renamed::NotSupported,
        })
    }
}
