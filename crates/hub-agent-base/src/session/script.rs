//! A session driver that answers from a script file, for tests. It is in no adapter, so only
//! a test (or a test build that turns on the `fake` feature) can reach it.
//!
//! The script is JSON, read again on every call (and on every command of a live session), so a
//! test can change the answers by rewriting the file. Reading sessions:
//!
//! ```json
//! {
//!   "existing": [{"agentSessionId": "8f1c...", "title": "Refactor main", "updatedAt": 1765180800}],
//!   "listError": null,
//!   "listHang": false,
//!   "history": {
//!     "8f1c...0001": {"items": [{"type": "user", "text": "hi"}], "title": "Refactor main", "titleByUser": true, "updatedAt": 1765181000},
//!     "8f1c...0002": {"error": {"kind": "history_missing"}},
//!     "8f1c...0003": {"hang": true}
//!   },
//!   "rename": {"result": "done", "error": null, "hang": false}
//! }
//! ```
//!
//! Missing keys are empty (`[]`, `null`, `false`, `{}`). An error is `{"kind", "message"}`, `kind`
//! one of `history_missing`, `cli_not_found`, `spawn`, `protocol`, `rejected`, `exited`, `io`,
//! `plugins` (the [`DriverError`] of that name; `message` is its text, where it has one). A hang
//! never answers. A script that cannot be read or is not of this shape is
//! `DriverError::Protocol("script: <why>")`. `rename` answers [`SessionDriver::rename`]: with
//! `hang` it never answers, else an `error` is returned, else `result`: `done` or
//! `not_supported` (also when missing).
//!
//! Live sessions (DESIGN-05 K113), under the key `live`:
//!
//! ```json
//! {
//!   "live": {
//!     "start": {
//!       "delayMs": 0, "hang": false, "error": null, "agentSessionId": null,
//!       "models": [{"id": "default", "name": "Default"}], "model": "default",
//!       "modes": [{"id": "default", "name": "Ask before edits"}], "mode": "default",
//!       "efforts": [{"id": "high", "name": "High"}], "effort": "high",
//!       "canSendNow": false, "events": []
//!     },
//!     "prompts": [
//!       {"match": "tool", "steps": [
//!         {"type": "tool_call", "data": {"toolCallId": "t1", "title": "Read a.rs"}},
//!         {"delayMs": 200},
//!         {"type": "tool_result", "data": {"toolCallId": "t1", "ok": true}},
//!         {"type": "tool_call", "data": {"toolCallId": "t2", "title": "Run ls", "kind": "execute", "target": "ls", "input": "{\n  \"command\": \"ls\"\n}"}},
//!         {"type": "tool_result", "data": {"toolCallId": "t2", "ok": true, "output": "a.rs"}},
//!         {"type": "turn_ended", "data": {"reason": "done"}}
//!       ]},
//!       {"steps": [{"type": "turn_ended", "data": {"reason": "done"}}]}
//!     ],
//!     "answers": [{"match": "allow", "steps": [{"type": "turn_ended", "data": {"reason": "done"}}]}],
//!     "commands": [
//!       {"match": "keep", "steps": [
//!         {"delayMs": 1500},
//!         {"type": "compact_ended", "data": {"ok": true}},
//!         {"type": "turn_ended", "data": {"reason": "done"}}
//!       ]},
//!       {"match": "refuse", "error": {"kind": "rejected", "message": "no"}},
//!       {"steps": []}
//!     ],
//!     "addPrompts": [{"match": "plan B", "error": null, "read": "step", "turnDelayMs": 0, "steps": []}],
//!     "sendNow": {"reply": "ok", "message": "", "delayMs": 0, "read": true},
//!     "forceSendNow": {"reply": "ok", "message": "", "delayMs": 0, "read": true,
//!       "steps": [{"type": "turn_ended", "data": {"reason": "done"}}]},
//!     "interrupt": {"reply": "ok", "message": "", "delayMs": 0, "endTurn": true, "unread": "drop", "steps": []},
//!     "stopTask": [{"match": "b1", "reply": "ok", "message": "", "delayMs": 0, "steps": []}],
//!     "setModel": {"reply": "ok", "message": "", "delayMs": 0},
//!     "setMode": {"reply": "ok", "message": "", "delayMs": 0},
//!     "setEffort": {"reply": "ok", "message": "", "delayMs": 0},
//!     "rename": {"reply": "ok", "message": "", "delayMs": 0},
//!     "listExisting": {"reply": "ok", "message": "", "delayMs": 0, "existing": []},
//!     "close": {"exit": true}
//!   }
//! }
//! ```
//!
//! A step is the JSON of a [`super::SessionEvent`], or `{"delayMs": N}` (the next step comes N
//! milliseconds later, on Tokio's clock). Missing keys take the values shown above, except
//! that `start` has no models, modes or efforts (`[]`, `null`), `prompts`, `answers`, `commands`,
//! `addPrompts` and `stopTask` are `[]`, and `rename` and `listExisting` are `{"reply": "not_supported"}`.
//! For example, a step can be `{"type":"background","data":{"items":[…]}}` or
//! `{"type":"reply_arrived","data":{}}`; and a `turn_ended` followed by `{"delayMs": N}` and
//! `{"type":"turn_started","data":{}}` is a turn the agent starts by itself.
//! A picture card (the Hub's own picture tool) is a `tool_call` of kind `picture` with its
//! `picture`, and a `tool_result` with the picture it showed:
//!
//! ```json
//! {"type": "tool_call", "data": {"toolCallId": "p1", "title": "Flow", "kind": "picture", "target": "Flow", "picture": {"path": "C:\\d\\flow.html", "title": "Flow"}}},
//! {"type": "tool_result", "data": {"toolCallId": "p1", "ok": true, "output": "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4e.", "picture": {"id": "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e"}}}
//! ```
//!
//! - `start`: an `error` is returned, `hang` never answers, `delayMs` waits first. Resuming
//!   follows `history` as above and puts a `history` event first; a new session gets
//!   `agentSessionId`, or a new UUID. Then a `ready` event, then `events`. `canSendNow` is what
//!   `can_send_now` answers for the whole session.
//! - A prompt puts `turn_started`, then the steps of the first rule of `prompts` with no
//!   `match` or whose `match` is in the text (no rule: `turn_ended` done). A rule with an `error`
//!   returns it and puts nothing.
//! - An answer to a request handed out and not closed puts `request_closed` (answered, with the
//!   labels of the options picked), then the steps of the first rule of `answers` with no
//!   `match` or whose `match` is in the answer's JSON. A `refuse` puts `request_closed`
//!   (answered, `Replied`) and nothing else.
//! - A Hub command (`run_command`) takes the first rule of `commands` with no `match` or whose
//!   `match` is in the command's text (`/compact keep x`). A rule with an `error` returns it
//!   and puts nothing. Else it puts `turn_started`, then what the command starts with
//!   (`compact_started` manual for `compact`), then the rule's `steps`; with no rule,
//!   `compact_ended` ok and `turn_ended` done. An interrupt does not add `compact_ended`: to
//!   play a CLI reporting the compaction failed, put it in `interrupt.steps`.
//! - A prompt given with `add_prompt` takes the first rule of `addPrompts` with no `match` or
//!   whose `match` is in the text (no rule: `read` `step`, no `steps`). A rule with an `error`
//!   returns it and puts nothing. Else the prompt is unread until its `prompt_taken`, which
//!   comes as `read` says:
//!   - `step`: once the `delayMs` being waited for is over (at once when there is none), with
//!     `midTurn` true, then the rule's `steps`, then the rest of the turn. While a request is
//!     open or a compaction runs, only after `request_closed` or `compact_ended`;
//!   - `turn`: the turn goes on to its `turn_ended`; `turnDelayMs` later a new `turn_started`,
//!     `prompt_taken` with `midTurn` false, and the rule's `steps` (`turn_ended` done when
//!     empty). The other prompts unread by then, and those added during `turnDelayMs`, are read
//!     in the same new turn with `midTurn` true; a `turn_ended` in their `steps` is left out,
//!     as the first prompt's `steps` end the turn;
//!   - `never`: it stays unread.
//!
//!   A `step` prompt still unread at `turn_ended` starts a new turn as `turn` does, with no
//!   delay. With no turn running, any prompt but a `never` one starts a turn at once. A step
//!   `{"type":"prompt_dropped","data":{"promptId":"p2","reason":"no"}}` makes that prompt no
//!   longer unread.
//! - `send_now` follows `sendNow`, or `forceSendNow` when forced, and returns a
//!   [`super::Reply`] at once. With nothing unread that is already `Ok`. `reject` and `hang`
//!   answer as for `interrupt` and change nothing else. An `ok` cancels the open requests (one just answered is closed as answered), waits
//!   `delayMs`, hands out `prompt_taken` (`midTurn` true) for every unread prompt when `read`
//!   (also the `turn` and `never` ones; the `steps` of their rules are not played), then answers.
//!   After that come the steps the turn had left, without the `delayMs` being waited for when
//!   `read`; a forced one with `read` drops them and puts its own `steps`. With `read` false the
//!   prompts stay unread, and closing the requests does not make the agent read them. Between
//!   turns, a `send_now` with `read` starts the new turn at once, its first prompt with
//!   `midTurn` false.
//! - `interrupt`, `setModel`, `setMode`, `setEffort` and `rename` return a [`super::Reply`] at once; `reply`
//!   says what it gets (`ok`, `reject` with `message`, or `hang`: never), `delayMs` after the
//!   steps before it. An interrupt that is `ok` drops the steps not handed out yet, cancels the
//!   open requests, hands out `prompt_dropped` (`reason` null) for each unread prompt, puts its
//!   `steps`, then `turn_ended` interrupted when `endTurn` and a turn is
//!   running. With `"unread": "defer"` it hands out `prompt_deferred` instead, and the next turn
//!   that a prompt starts has a `prompt_taken` (`midTurn` false) for each of those after its
//!   `turn_started`. A prompt added before that `turn_ended` is read in a new turn. A switch that is `ok` hands out `model_changed`/`mode_changed`/`effort_changed`
//!   (with the efforts last handed out); a `rename` that is
//!   `ok` hands out nothing. Unlike the others, `rename` defaults to `not_supported`: no
//!   [`super::Reply`] (`Ok(None)`).
//! - `listExisting` answers a live session's `list_existing` as `rename` is answered (also
//!   `not_supported` by default), an `ok` with its own `existing`. That list is apart from the
//!   top-level one, so a test can tell where a list came from.
//! - `stop_task` takes the first rule of `stopTask` with no `match` or whose `match` is in the
//!   task id (no rule: `{"reply": "ok", "steps": []}`), and returns a [`super::Reply`] at once:
//!   `ok` gets `Ok` (after `delayMs`), then the rule's `steps` follow (for example a
//!   `background` without that task); `reject` gets `Rejected(message)`; `hang` never answers.
//!   It drops no step not handed out yet and leaves the turn alone: its answer comes after
//!   those steps.
//! - `close` ends the session with `exited` (`reason` null), unless `exit` is `false`; `kill`
//!   ends it with `exited` (`terminated`).
//!
//! A top-level `"log": "<path>"` appends each call, once the script is read, as one line of
//! JSON to that file: `{"call":"prompt","agentSessionId":"8f1c...","text":"hi"}` (the
//! [`ScriptCall`], its fields in camelCase). A rename is
//! `{"call":"rename","agentSessionId":"8f1c...","title":"My name"}`, and in a live session
//! `{"call":"live_rename",…}` with the same fields; a listing asked of a live session is
//! `{"call":"live_list_existing","agentSessionId":"8f1c..."}`. `add_prompt` is
//! `{"call":"add_prompt","agentSessionId":"8f1c...","promptId":"p2","text":"hi"}`, `send_now` is
//! `{"call":"send_now","agentSessionId":"8f1c...","force":false}`. `kill` reads no script: it uses
//! the path the session read last. It lets a test in another process (the core run by the browser tests)
//! see which calls were made. A prompt with pictures has `"pictures":[{"mediaType","base64Len"}]` too.
//! A `start` given the Hub's MCP endpoint ([`super::AgentMcpSpec`]) logs it under `agentMcp`:
//! `{"mcpUrl", "key", "guideFile", "extraDirs", "autoAllow", "allowAll"}` (no guide text; the key
//! on purpose, so a test can see the key the core gave); without one the line has no `agentMcp`.
//! One given a project's plugin switches ([`super::PluginSwitches`]) logs them under `plugins`:
//! `{"market", "hub", "folders", "switches": {"jira": false}}`; without any the line has no
//! `plugins`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{
    AgentCtx, AgentMcpSpec, Answer, Choice, DriverError, ExistingSession, Item, LiveSession,
    PluginSwitches, Prompt, Renamed, SessionDriver, SessionEvent, StartSpec, Transcript,
};

mod live;

#[cfg(test)]
mod tests;

use live::{ScriptLive, Step};

/// A call made to a [`ScriptDriver`] or a live session it started, with what it was given.
/// JSON (a line of the log): `{"call":"start","cwd":"D:\\w","resume":null,"dir":null}`.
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
    /// A Hub command: `{"call":"command","agentSessionId":"8f1c...","name":"compact","args":null}`.
    Command {
        agent_session_id: String,
        name: String,
        args: Option<String>,
    },
    Interrupt {
        agent_session_id: String,
    },
    /// A stop of one piece of background work:
    /// `{"call":"stop_task","agentSessionId":"8f1c...","taskId":"b1pk0n6hl"}`.
    StopTask {
        agent_session_id: String,
        task_id: String,
    },
    Answer {
        agent_session_id: String,
        request_id: String,
        answer: Answer,
    },
    /// `{"call":"refuse","agentSessionId":"8f1c...","requestId":"q1","words":"Why?"}`.
    Refuse {
        agent_session_id: String,
        request_id: String,
        words: String,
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
    /// A rename of a session not running:
    /// `{"call":"rename","agentSessionId":"8f1c...","title":"My name"}`.
    Rename {
        agent_session_id: String,
        title: String,
    },
    /// A rename of a live session: `{"call":"live_rename","agentSessionId":"8f1c...","title":"My name"}`.
    LiveRename {
        agent_session_id: String,
        title: String,
    },
    /// A listing asked of a live session: `{"call":"live_list_existing","agentSessionId":"8f1c..."}`.
    LiveListExisting {
        agent_session_id: String,
    },
    Close {
        agent_session_id: String,
    },
    Kill {
        agent_session_id: String,
    },
}

/// A picture of a prompt, as logged: `{"mediaType":"image/png","base64Len":128}`.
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

/// The Hub's MCP endpoint a `start` was given ([`super::AgentMcpSpec`]), as logged: without the
/// guide text (the guide file holds it). The key is logged on purpose: this driver is for tests
/// only, and a test needs to see the key the core gave.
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

/// The plugin switches a `start` was given ([`PluginSwitches`]), as logged.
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

/// Where calls are recorded; shared by a [`ScriptDriver`] and the live sessions it starts.
#[derive(Debug, Clone, Default)]
struct Recorder {
    calls: Arc<Mutex<Vec<ScriptCall>>>,
}

impl Recorder {
    /// Records `call` in memory, so it is seen even when the script cannot be read.
    fn record(&self, call: ScriptCall) {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(call);
    }

    /// Records `call`, reads the script at `path`, and appends `call` to the script's log.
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

/// Answers from the script file at its path, and records every call, those of the live
/// sessions it started included. See the module documentation.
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

    /// The calls made so far, in order.
    pub fn calls(&self) -> Vec<ScriptCall> {
        self.recorder.calls()
    }

    fn read(&self, call: ScriptCall) -> Result<Script, DriverError> {
        self.recorder.read(&self.script, call)
    }
}

/// Appends `call` as one line of JSON to `log`, when there is one. A write that fails is
/// skipped on purpose (DESIGN-05 K124): the log only lets tests watch the calls, the calls are
/// still in memory, and the answer to the call must not change because of it.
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

/// The `live` part of a script.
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
    events: Vec<ScriptStep>,
}

/// Steps to put when what was received contains `match` (always, without one).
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

/// The first rule of `rules` that matches `text`.
fn first_match(rules: Vec<Rule>, text: &str) -> Option<Vec<ScriptStep>> {
    rules
        .into_iter()
        .find(|rule| rule.matches(text))
        .map(|rule| rule.steps)
}

/// What a prompt or a Hub command gets when its text contains `match` (always, without one):
/// `error` refuses it, else `steps` follow the events it starts with.
#[derive(Debug, Deserialize)]
struct RefusingRule {
    #[serde(default, rename = "match")]
    pattern: Option<String>,
    #[serde(default)]
    steps: Vec<ScriptStep>,
    #[serde(default)]
    error: Option<ScriptError>,
}

/// The first rule of `rules` that matches `text`.
fn first_refusing_match(rules: Vec<RefusingRule>, text: &str) -> Option<RefusingRule> {
    rules
        .into_iter()
        .find(|rule| rule.pattern.as_deref().is_none_or(|p| text.contains(p)))
}

/// When the agent reads a prompt added while a turn runs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReadAt {
    /// After the step it is in.
    #[default]
    Step,
    /// In a new turn after this one.
    Turn,
    Never,
}

/// What a prompt added while a turn runs gets when its text contains `match` (always, without
/// one): `error` refuses it.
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

/// The first rule of `rules` that matches `text`; with none, read after the step.
fn add_prompt_rule(rules: Vec<AddPromptRule>, text: &str) -> AddPromptRule {
    rules
        .into_iter()
        .find(|rule| rule.pattern.as_deref().is_none_or(|p| text.contains(p)))
        .unwrap_or_default()
}

/// What `send_now` gets. Only a forced one uses `steps`; `None` is a `turn_ended` done.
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

/// One step of a script: wait, or hand out an event.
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

/// What a command that returns a [`super::Reply`] gets.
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

/// What [`SessionDriver::rename`] gets: with `hang` no answer, else `error`, else `result`.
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

/// What a live session's `rename` gets. Not a [`SwitchScript`]: when missing it is
/// `not_supported`, not `ok`.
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

/// As [`ReplyKind`], for what an agent may have no way to do.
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

/// What an interrupt does with the unread prompts.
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

/// What a stop of one piece of background work gets when its task id contains `match` (always,
/// without one): `reply` (after `delayMs`), then `steps` when it is `ok`.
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

/// The first rule of `rules` that matches `task_id`; with none, `ok` and no steps.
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
}

impl Default for CloseScript {
    fn default() -> CloseScript {
        CloseScript { exit: true }
    }
}

/// A new session id: the 128 bits of a ULID, written as a lowercase UUID.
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

/// One entry of `history`.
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
