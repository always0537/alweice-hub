//! A live Claude Code session: `claude` kept running, driven over stream-json on stdin and
//! stdout and the control protocol (`initialize`, `can_use_tool`, `hook_callback`, `interrupt`,
//! `set_model`, `set_permission_mode`, `apply_flag_settings`, `stop_task`, `rename_session`,
//! `get_settings`: for the effort in use, at the start and after each switch, and
//! `get_context_usage`: once at the start, for the model and the context in use, and once after
//! the `result` of a manual compaction that succeeded, for the context left).
//!
//! The official Claude Agent SDK (Python) is the only description of that protocol, so what it
//! does is ported from it; each ported function names its source and the SDK version, and
//! says why where it differs. What the SDK does not have is the Hub's own, written from
//! recordings:
//! - `rename_session` ([`LiveSession::rename`]), which the SDK does not send (0.2.193): its
//!   shape is the one Claude Code 2.1.346 answered;
//! - `get_settings` and `apply_flag_settings` ([`LiveSession::set_effort`]), which the SDK does
//!   not send either (0.2.205): as Claude Code 2.1.358 took and answered them;
//! - prompts given while a turn runs ([`LiveSession::add_prompt`], [`unread`]): the SDK
//!   (0.2.205) does not tell whether one was read; from Claude Code 2.1.356;
//! - reading them at once ([`LiveSession::send_now`]): the request `background_tasks` and the
//!   `send_now` of `interrupt`, neither in the SDK (0.2.205); from Claude Code 2.1.356;
//! - taking them back on a Stop: the `cancel_queued` of `interrupt`, likewise.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use hub_agent_base::AgentKind;
use hub_agent_base::agent_mcp::{SERVER_NAME, TOOL_TIMEOUT};
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, Choice, DriverError, HubCommand, LineOrExit, LiveSession,
    PluginSwitches, Prompt, REPLIED, Reply, RequestOutcome, SessionEvent, StartSpec, StdioProcess,
    Trigger, command, valid_session_id,
};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::task::JoinHandle;

use super::Claude;
use super::paths::read_session_file;
use super::sessions::{account_dir, read_history};
use super::title::{agent_title_of, custom_title_of, head_and_tail};

mod background;
mod control;
mod stream;
mod unread;

#[cfg(test)]
mod tests;

/// The SDK version sent as `CLAUDE_AGENT_SDK_VERSION`. Each ported function names the SDK
/// version it was checked against, which may be newer than this.
pub(super) const SDK_VERSION: &str = "0.2.190";

const READS_SESSION_STATE: &str = "CLAUDE_CODE_SDK_READS_SESSION_STATE";

/// The modes a session can be switched to, with the adapter's names for them (K119). Only the
/// modes Claude Code 2.1.340 accepted in `set_permission_mode` when started as below:
/// `bypassPermissions` is refused without `--dangerously-skip-permissions`, and `manual` is
/// left out (it was taken as `default`, and the SDK's list of modes has no such mode).
const MODES: [(&str, &str); 5] = [
    ("default", "Ask before edits"),
    ("acceptEdits", "Accept edits"),
    ("plan", "Plan"),
    ("dontAsk", "Don't ask"),
    ("auto", "Auto"),
];

/// How a session is started: a new one with the id the Hub made, or going on with one.
#[derive(Debug, Clone, Copy)]
pub(super) enum Launch<'a> {
    New(&'a str),
    Resume(&'a str),
}

/// The arguments `claude` is run with.
///
/// ported from claude-agent-sdk 0.2.205 _internal/transport/subprocess_cli.py _build_command
/// (the order it writes them in; a value flag is one `--flag=value` argument, except
/// `--settings`, which the SDK writes as two (`--settings`, the value) because Claude Code
/// 2.0.69 and older do not read `--settings=<value>`; the fixed `stream-json` values are
/// separate). The options the Hub uses, as SDK options:
/// - `system_prompt={"type": "preset", "preset": "claude_code"}`: no `--system-prompt`; with
///   `agent_mcp`, `"append"` is the Hub's guide (written as a file, see below);
/// - `allowed_tools=["mcp__alweice-hub"]`, every tool of the Hub's MCP server, with `allow_all`;
///   otherwise `["mcp__alweice-hub__<tool>", …]`, those in `auto_allow`; only with `agent_mcp`;
/// - `permission_prompt_tool_name="stdio"` (what the SDK sets when `can_use_tool` is given);
/// - `resume` or `session_id`;
/// - `settings='{"showThinkingSummaries":true}'`: the thinking streams as summaries instead of
///   empty pieces (PRD-12 decision 20); with `plugins`, also `"enabledPlugins": {"<name>@<Hub's
///   marketplace>": <on>, …}`, which wins over the user's and the project's own settings
///   (ADR-54-1);
/// - `add_dirs=[…]`: the folders in `extra_dirs`, only with `agent_mcp`;
/// - `mcp_servers={"alweice-hub": {"type": "http", "url": …, "headers": {"Authorization":
///   "Bearer …"}}}`: the Hub's own MCP endpoint, only with `agent_mcp` (no
///   `--strict-mcp-config`: the user's own MCP servers stay, PRD-24 acceptance 13);
/// - `include_partial_messages=True`;
/// - `extra_args={"replay-user-messages": None}`: the CLI hands each prompt back when the agent
///   reads it ([`unread`]);
/// - `permission_mode="auto"`: every session starts in auto mode;
/// - `setting_sources` and `model` not set: no `--setting-sources` or `--model`, so the CLI
///   picks the model from its own settings (the Hub asks it which with `get_context_usage`).
///
/// Where it differs from the SDK, and why:
/// - The guide goes out as `--append-system-prompt-file=<file>`, where the SDK writes the
///   preset's `append` as `--append-system-prompt=<text>`. The guide is several lines, and
///   npm's `claude.cmd` cannot take an argument with a line break: Rust's std refuses `\r` and
///   `\n` in the arguments of a batch file. The SDK refuses a `.cmd` CLI outright
///   (`_reject_windows_batch_cli`), so it never meets this (ADR-24-2; tried with Claude Code
///   2.1.345, PRD-24 `probe/claude-probe4.jsonl`).
/// - `mcp_servers` goes out as one `--mcp-config=<JSON>` argument, where the SDK writes two
///   (`--mcp-config`, the JSON). One argument, like every other value flag here (the SDK's own
///   `_flag_with_value` says all after `=` is the value), keeps the end of the value clear:
///   `--mcp-config <configs...>` takes any number of values. Tried with Claude Code 2.1.345
///   (PRD-24 `probe/claude-probe4.jsonl`).
/// - The Hub's MCP server has a `timeout` ([`TOOL_TIMEOUT`]), which the SDK's
///   `McpHttpServerConfig` does not list; Claude Code reads it all the same.
pub(super) fn args(
    launch: Launch<'_>,
    agent_mcp: Option<&AgentMcpSpec>,
    plugins: Option<&PluginSwitches>,
) -> Vec<String> {
    let session = match launch {
        Launch::New(id) => format!("--session-id={id}"),
        Launch::Resume(id) => format!("--resume={id}"),
    };
    let mut out: Vec<String> = ["--output-format", "stream-json", "--verbose"]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
    if let Some(mcp) = agent_mcp {
        // One argument each: std quotes the path if it needs to (it may hold spaces).
        out.push(format!(
            "--append-system-prompt-file={}",
            mcp.guide_file.display()
        ));
        if mcp.allow_all {
            out.push(format!("--allowedTools=mcp__{SERVER_NAME}"));
        } else if !mcp.auto_allow.is_empty() {
            let tools: Vec<String> = mcp
                .auto_allow
                .iter()
                .map(|tool| format!("mcp__{SERVER_NAME}__{tool}"))
                .collect();
            out.push(format!("--allowedTools={}", tools.join(",")));
        }
    }
    out.extend(
        [
            "--permission-prompt-tool=stdio",
            // Every session starts in auto mode, whatever the settings say.
            "--permission-mode=auto",
            &session,
            "--settings",
            &settings(plugins),
        ]
        .iter()
        .map(|arg| arg.to_string()),
    );
    if let Some(mcp) = agent_mcp {
        // `--add-dir <directories...>` takes any number of values: one `=` argument each.
        out.extend(
            mcp.extra_dirs
                .iter()
                .map(|dir| format!("--add-dir={}", dir.display())),
        );
        out.push(format!("--mcp-config={}", mcp_config(mcp)));
    }
    out.extend(
        [
            "--include-partial-messages",
            "--replay-user-messages",
            "--input-format",
            "stream-json",
        ]
        .iter()
        .map(|arg| arg.to_string()),
    );
    out
}

/// The value of `--settings`.
fn settings(plugins: Option<&PluginSwitches>) -> String {
    let mut settings = json!({"showThinkingSummaries": true});
    if let Some(plugins) = plugins.filter(|plugins| !plugins.switches.is_empty()) {
        settings["enabledPlugins"] = plugins.by_id().collect();
    }
    settings.to_string()
}

/// The value of `--mcp-config`: the Hub's own MCP endpoint over HTTP, with this launch's key. Without
/// a `timeout` Claude Code 2.1.358 gives up on a call after 60 seconds.
fn mcp_config(mcp: &AgentMcpSpec) -> String {
    json!({"mcpServers": {SERVER_NAME: {
        "type": "http",
        "url": mcp.mcp_url,
        "headers": {"Authorization": format!("Bearer {}", mcp.key)},
        "timeout": TOOL_TIMEOUT.as_millis() as u64,
    }}})
    .to_string()
}

/// What is changed in the inherited environment for `claude`: set, then removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChildEnv {
    pub set: Vec<(OsString, OsString)>,
    pub remove: Vec<OsString>,
}

/// The environment changes for `claude`, from the environment the Hub inherited.
///
/// ported from claude-agent-sdk 0.2.190 _internal/transport/subprocess_cli.py connect (the
/// environment it builds), with these SDK options: `env={"CLAUDE_CODE_ENTRYPOINT":
/// "local-agent"}` (so the session shows up in Claude Code's own `/resume` list), plus
/// `CLAUDE_CONFIG_DIR` for an account that is not the default one; no `client_app` (and no
/// derived one: the SDK derives it only for the CLI it bundles, never for a `claude` found on
/// PATH); no `enable_file_checkpointing`; `cwd` the working folder. No OpenTelemetry trace is
/// passed on, as the SDK does when `opentelemetry` is not installed.
///
/// Difference, on purpose: the default account (`dir` is `None`) removes an inherited
/// `CLAUDE_CONFIG_DIR`. `options.env` can only set variables, so the SDK leaves it; but the
/// account is the one `CLAUDE_CONFIG_DIR` names, and a value from the shell that started the
/// core would run the default account's session in another account (DESIGN-05 K18).
pub(super) fn child_env(
    inherited: &[(OsString, OsString)],
    dir: Option<&Path>,
    cwd: &Path,
) -> ChildEnv {
    let mut set: Vec<(OsString, OsString)> =
        vec![("CLAUDE_CODE_ENTRYPOINT".into(), "local-agent".into())];
    let mut remove: Vec<OsString> = vec![
        // So the CLI does not take itself to run inside another Claude Code.
        "CLAUDECODE".into(),
        // A label from an outer SDK session names that session's app.
        "CLAUDE_AGENT_SDK_DERIVED_CLIENT_APP".into(),
    ];
    match dir {
        Some(d) => set.push(("CLAUDE_CONFIG_DIR".into(), d.as_os_str().to_owned())),
        None => remove.push("CLAUDE_CONFIG_DIR".into()),
    }
    set.push(("CLAUDE_AGENT_SDK_VERSION".into(), SDK_VERSION.into()));
    let has_reads = inherited.iter().any(|(key, _)| {
        key.to_str()
            .is_some_and(|k| k.eq_ignore_ascii_case(READS_SESSION_STATE))
    });
    if !has_reads {
        set.push((READS_SESSION_STATE.into(), "1".into()));
    }
    set.push(("PWD".into(), cwd.as_os_str().to_owned()));
    ChildEnv { set, remove }
}

/// A control request of the Hub's waiting for the CLI's answer.
enum Pending {
    Interrupt(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    Model(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
    Mode(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
    StopTask(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    /// `background_tasks`, for `send_now`.
    ToBackground(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    /// `interrupt` with `send_now`.
    StopStep(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    Rename(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    /// `get_context_usage` after a compaction: its answer becomes a `Usage` event.
    Usage,
    /// `apply_flag_settings` with this effort.
    Effort(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
    /// `get_settings`: its answer becomes an `EffortChanged` event.
    Settings(Asker),
}

/// What a `get_settings` follows.
enum Asker {
    /// Nobody waits for the answer.
    Nobody,
    /// A `set_model`, which had taken effect.
    Model(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    /// An `apply_flag_settings` with this effort: taken when it is the one in use.
    Effort(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
}

/// A manual compaction (`/compact`, sent by [`LiveSession::run_command`]) of the turn that
/// runs: what the CLI said of it so far (PRD-21).
#[derive(Debug, Default)]
struct Manual {
    /// Its `CompactEnded` has been queued.
    ended: bool,
    /// The CLI said it succeeded (`compact_result` `success`, or a `compact_boundary`).
    ok: bool,
    /// The CLI's `compact_error`, when it failed.
    error: Option<String>,
    /// The text of the `<synthetic>` message the CLI sent during it (why it failed).
    synthetic: Option<String>,
}

/// One model `initialize` offered.
#[derive(Debug, Clone)]
struct Model {
    value: String,
    name: String,
    /// The model id it stands for now (`system` `init` messages name this one).
    resolved: Option<String>,
    /// The efforts it takes; empty when it has none.
    efforts: Vec<Choice>,
}

/// A running `claude`. See the module documentation.
pub(super) struct ClaudeLive {
    process: StdioProcess,
    session_id: String,
    /// The account's folder and the working folder: where the session's file is.
    account: PathBuf,
    cwd: PathBuf,
    /// The title read after the last turn, while it is being read. Kept here so a cancelled
    /// `next_event` goes on waiting for it (K44).
    title_task: Option<JoinHandle<Option<(String, bool)>>>,
    /// The last title handed out, with whether it was the user's own name.
    title: Option<(String, bool)>,
    /// Events read but not handed out yet.
    queue: VecDeque<SessionEvent>,
    /// Lines to write on stdin before reading on: answers to the CLI's control requests, and
    /// the Hub's own requests that a line read calls for ([`ClaudeLive::ask_usage`]). Kept here
    /// so a `next_event` cancelled part way still writes them.
    outbox: VecDeque<Value>,
    /// The CLI's `can_use_tool` requests waiting for an answer, by request id.
    requests: HashMap<String, control::Asked>,
    /// The Hub's control requests waiting for the CLI's answer, by request id.
    pending: HashMap<String, Pending>,
    /// How many control requests the Hub has sent.
    sent: u64,
    models: Vec<Model>,
    /// The model in use, as one of `models` when known.
    model: Option<String>,
    /// The effort in use; `None` when it is not known or the model has none.
    effort: Option<String>,
    /// The CLI answered the `get_settings` of the start.
    tells_settings: bool,
    /// The model id the last `system` `init` named (such as `claude-opus-5-5`), as it is: the
    /// key of the current model in a `result`'s `modelUsage`. A switch does not change it; the
    /// next turn's `init` names the new model.
    init_model: Option<String>,
    /// The permission mode in use.
    mode: Option<String>,
    /// The id of the message whose text is streaming.
    message_id: Option<String>,
    /// How many messages got an id of the Hub's (`m<n>`), for text before any `message_start`.
    unnamed: u64,
    /// The tool calls handed out (an `assistant` message may be repeated), each with its
    /// tool's name, which its result is read by.
    tool_calls: HashMap<String, String>,
    /// A turn runs: a prompt or a Hub command (`run_command`) was sent, the agent read an unread
    /// prompt, or the CLI started one by itself (its `init`), and its `result` has not come yet.
    in_turn: bool,
    /// An interrupt was sent during this turn: its `result` ends it as interrupted.
    interrupted: bool,
    /// The manual compaction of this turn, from `run_command` to its `result`.
    manual: Option<Manual>,
    /// An automatic compaction of this turn started (`status` `compacting`) and has not ended.
    auto_running: bool,
    /// A compaction's boundary came during this turn: when its `result` has no usage (a
    /// manual compaction's has none), the usage is asked for again.
    usage_after_result: bool,
    /// The prompts of `add_prompt` the agent has not read yet, in the order they were given.
    unread: VecDeque<unread::Unread>,
    /// This CLI has said of some prompt that it was read (any `command_lifecycle` or `isReplay`
    /// line): one that never does is too old to.
    tells_reads: bool,
    /// How far a `send_now` that stops the agent's step has come.
    step_stop: unread::StepStop,
    /// The background work, handed out whenever it changes (DESIGN-19 D2–D4).
    work: background::Work,
    /// `Exited` has been handed out.
    exited: bool,
}

impl ClaudeLive {
    fn new(
        process: StdioProcess,
        session_id: String,
        account: PathBuf,
        cwd: PathBuf,
    ) -> ClaudeLive {
        ClaudeLive {
            process,
            session_id,
            account,
            cwd,
            title_task: None,
            title: None,
            queue: VecDeque::new(),
            outbox: VecDeque::new(),
            requests: HashMap::new(),
            pending: HashMap::new(),
            sent: 0,
            models: Vec::new(),
            model: None,
            effort: None,
            tells_settings: false,
            init_model: None,
            mode: None,
            message_id: None,
            unnamed: 0,
            tool_calls: HashMap::new(),
            in_turn: false,
            interrupted: false,
            manual: None,
            auto_running: false,
            usage_after_result: false,
            unread: VecDeque::new(),
            tells_reads: false,
            step_stop: unread::StepStop::No,
            work: background::Work::default(),
            exited: false,
        }
    }

    /// A new control request id.
    ///
    /// ported from claude-agent-sdk 0.2.190 _internal/query.py _send_control_request (the id:
    /// a counter and 4 random bytes in hex)
    fn next_request_id(&mut self) -> String {
        self.sent += 1;
        let random = uuid::Uuid::new_v4().simple().to_string();
        format!("req_{}_{}", self.sent, &random[..8])
    }

    /// Writes the user message `prompt` (a prompt, or a Hub command as the user would type it),
    /// with `uuid` as the client's id for it when given. The text is a JSON string value, as it
    /// is; with pictures the content is a list of blocks, the pictures first.
    ///
    /// ported from claude-agent-sdk 0.2.190 client.py ClaudeSDKClient.query (the user
    /// message it writes for a string prompt, with its default `session_id`). Checked against
    /// 0.2.205: it passes the message through _internal/query.py stamp_user_message, which
    /// changes nothing unless the `verbatim_prompts` option is set; the Hub does not set it. Then
    /// through Query.track_prompt, which gives it a `uuid` only when `read_until_idle` is on;
    /// the Hub gives one only to the prompts it has to tell apart. A message with blocks is one
    /// the SDK's caller writes as a dict, which query passes on as it is.
    async fn send_user(&mut self, prompt: &Prompt, uuid: Option<&str>) -> Result<(), DriverError> {
        let mut message = json!({
            "type": "user",
            "message": {"role": "user", "content": content_of(prompt)},
            "parent_tool_use_id": null,
            "session_id": "default",
        });
        if let Some(uuid) = uuid {
            message["uuid"] = json!(uuid);
        }
        self.process.send_line(&message).await
    }

    /// Writes a control request; returns its id.
    async fn send_request(&mut self, request: Value) -> Result<String, DriverError> {
        let request_id = self.next_request_id();
        let line = json!({"type": "control_request", "request_id": request_id, "request": request});
        self.process.send_line(&line).await?;
        Ok(request_id)
    }

    /// Refuses every request still waiting, so the agent goes on without its answer.
    async fn close_requests(&mut self) -> Result<(), DriverError> {
        let mut waiting: Vec<String> = self.requests.keys().cloned().collect();
        waiting.sort();
        for id in waiting {
            let line = control::success(&self.requests[&id].request_id, control::not_answered());
            self.process.send_line(&line).await?;
            self.requests.remove(&id);
            self.queue.push_back(SessionEvent::RequestClosed {
                request_id: id,
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            });
        }
        Ok(())
    }

    /// Asks for the context in use (after a compaction); the answer comes back through
    /// `next_event` as a `Usage` event ([`ClaudeLive::take_response`]).
    ///
    /// ported from claude-agent-sdk 0.2.193 client.py get_context_usage (the request)
    fn ask_usage(&mut self) {
        self.ask_later("get_context_usage", Pending::Usage);
    }

    /// A line is taken in by the synchronous [`ClaudeLive::take_line`], which cannot write: its
    /// requests go into the outbox, written before the next line is read.
    ///
    /// ported from claude-agent-sdk 0.2.193 _internal/query.py _send_control_request (the line, as
    /// `send_request` writes it; the wait for the answer is `next_event`'s)
    fn ask_later(&mut self, subtype: &str, pending: Pending) {
        let request_id = self.next_request_id();
        self.outbox.push_back(json!({
            "type": "control_request",
            "request_id": request_id,
            "request": {"subtype": subtype},
        }));
        self.pending.insert(request_id, pending);
    }

    /// The model in use is `model` now. Its efforts are handed out at once, with none in use
    /// until the CLI has said which: it may have picked another one for this model.
    fn model_changed(&mut self, model: String, asker: Asker) {
        let before = (self.efforts(), self.effort.take());
        self.model = Some(model.clone());
        self.queue.push_back(SessionEvent::ModelChanged { model });
        let efforts = self.efforts();
        if before != (efforts.clone(), None) {
            self.queue.push_back(SessionEvent::EffortChanged {
                efforts,
                effort: None,
            });
        }
        self.ask_later("get_settings", Pending::Settings(asker));
    }

    fn efforts(&self) -> Vec<Choice> {
        self.models
            .iter()
            .find(|model| Some(&model.value) == self.model.as_ref())
            .map(|model| model.efforts.clone())
            .unwrap_or_default()
    }

    /// The effort in use by the answer to `get_settings`. Nothing else of it is read or logged:
    /// it has all the user's settings.
    fn effort_of(&self, settings: &Value) -> Option<String> {
        settings
            .pointer("/applied/effort")
            .and_then(Value::as_str)
            .filter(|_| !self.efforts().is_empty())
            .map(str::to_string)
    }

    /// Writes what is waiting in the outbox. A line leaves it before its write: one cut off by a
    /// cancelled call is finished by the process's next read or write. When stdin is gone the
    /// rest is dropped: the exit is read next.
    async fn flush(&mut self) {
        while let Some(line) = self.outbox.pop_front() {
            if self.process.send_line(&line).await.is_err() {
                self.outbox.clear();
                return;
            }
        }
    }

    /// Takes in one line of stdout: queues its events and the answers to write, then a
    /// `Background` event when the background work changed with it (DESIGN-19 D3). The
    /// `system` messages read are `init`, those with `permissionMode`, and `task_started`,
    /// `task_updated`, `task_notification` and `background_tasks_changed` (the background
    /// work); the Stop hook's input gives the schedules; `command_lifecycle` and `isReplay`
    /// lines tell which prompts were read. Lines of other types, and fields not
    /// known, are skipped (`session_state_changed`, which `CLAUDE_CODE_SDK_READS_SESSION_STATE`
    /// asks for, among them).
    fn take_line(&mut self, line: Value) {
        self.take_line_events(&line);
        if let Some(items) = self.work.changed() {
            self.queue.push_back(SessionEvent::Background { items });
        }
    }

    /// The events and answers of one line (see [`ClaudeLive::take_line`]).
    fn take_line_events(&mut self, line: &Value) {
        let Some(kind) = line.get("type").and_then(Value::as_str) else {
            return;
        };
        match kind {
            "control_response" => self.take_response(line),
            "control_request" => {
                // The Stop hook's input, `{}` when there is none (the SDK hands the callback
                // `request.get("input")`, and calls it only for a request with a
                // `request_id`): the schedules (DESIGN-19 D2). It is answered below.
                let request = line.get("request").unwrap_or(&Value::Null);
                if line.get("request_id").is_some()
                    && request.get("subtype").and_then(Value::as_str) == Some("hook_callback")
                    && request.get("callback_id").and_then(Value::as_str)
                        == Some(control::STOP_HOOK)
                {
                    let empty = Value::Object(serde_json::Map::new());
                    self.work
                        .take_stop_hook(request.get("input").unwrap_or(&empty));
                }
                match control::incoming(line) {
                    control::Incoming::Answer(reply) => self.outbox.push_back(reply),
                    control::Incoming::Ask(asked) => {
                        let (request, asked) = *asked;
                        self.requests.insert(request.request_id.clone(), asked);
                        self.queue.push_back(SessionEvent::Request(request));
                    }
                    control::Incoming::Nothing => {}
                }
            }
            // ported from claude-agent-sdk 0.2.190 _internal/query.py _read_messages (the CLI
            // gave up on the request: nothing is written back)
            "control_cancel_request" => {
                let Some(id) = line.get("request_id").map(control::id_text) else {
                    return;
                };
                if self.requests.remove(&id).is_some() {
                    self.queue.push_back(SessionEvent::RequestClosed {
                        request_id: id,
                        outcome: RequestOutcome::Cancelled,
                        label: None,
                        by: None,
                    });
                }
            }
            kind => self.take_message(kind, line),
        }
    }

    /// The CLI's answer to an interrupt, a switch, a stop or a rename: hands it to the waiting
    /// [`Reply`], and a switch that took effect becomes an event. A stop does not: the task's end
    /// comes later in the stream (`task_updated`, `background_tasks_changed`). Nor does a
    /// rename: the name comes back as a `Title` when the file is read after the next turn. The
    /// answer to `get_context_usage` after a compaction becomes a `Usage` event, from its
    /// `response` ([`starting_usage`]); an error answer, or one without the usage, none. The
    /// answer to `apply_flag_settings` only leads to a `get_settings`, whose answer tells the
    /// effort in use. An answer nothing waits for is skipped.
    ///
    /// ported from claude-agent-sdk 0.2.190 _internal/query.py _read_messages (an `error`
    /// answer is the error, its text `error` or `Unknown error`) and _send_control_request
    /// (a success answer's `response` is the result)
    fn take_response(&mut self, line: &Value) {
        let response = line.get("response").unwrap_or(&Value::Null);
        let Some(id) = response.get("request_id").map(control::id_text) else {
            return;
        };
        let Some(pending) = self.pending.remove(&id) else {
            return;
        };
        let result = if response.get("subtype").and_then(Value::as_str) == Some("error") {
            let text = response
                .get("error")
                .map_or_else(|| "Unknown error".to_string(), control::py_str);
            Err(DriverError::Rejected(text))
        } else {
            Ok(())
        };
        let ok = result.is_ok();
        // The caller may have stopped waiting: then nobody reads the result.
        match pending {
            Pending::Interrupt(reply) => {
                let _ = reply.send(result);
                self.stop_answered(ok, response);
            }
            Pending::Model(reply, model) => {
                // Answered once the effort is known: a caller that then reads it (as to set again
                // the one the user picked) must not take it for lost. A CLI that did not answer
                // before may never do.
                if ok && self.tells_settings {
                    self.model_changed(model, Asker::Model(reply));
                } else {
                    let _ = reply.send(result);
                    if ok {
                        self.model_changed(model, Asker::Nobody);
                    }
                }
            }
            Pending::Mode(reply, mode) => {
                let _ = reply.send(result);
                if ok {
                    self.mode = Some(mode.clone());
                    self.queue.push_back(SessionEvent::ModeChanged { mode });
                }
            }
            Pending::StopTask(reply) | Pending::Rename(reply) | Pending::ToBackground(reply) => {
                let _ = reply.send(result);
            }
            Pending::StopStep(reply) => {
                let _ = reply.send(result);
                self.step_stop_answered(response);
            }
            Pending::Usage => {
                let data = response.get("response").unwrap_or(&Value::Null);
                if ok && let Some((used, size)) = starting_usage(data) {
                    self.queue.push_back(SessionEvent::Usage { used, size });
                }
            }
            Pending::Effort(reply, effort) => {
                if ok {
                    // Claude Code answers so to any value, also one it does not know.
                    self.ask_later(
                        "get_settings",
                        Pending::Settings(Asker::Effort(reply, effort)),
                    );
                } else {
                    let _ = reply.send(result);
                }
            }
            Pending::Settings(asked) => {
                let effort = response
                    .get("response")
                    .filter(|_| ok)
                    .and_then(|settings| self.effort_of(settings));
                match asked {
                    Asker::Nobody => {}
                    Asker::Model(reply) => {
                        let _ = reply.send(Ok(()));
                    }
                    Asker::Effort(reply, wanted) => {
                        let taken = if effort.as_ref() == Some(&wanted) {
                            Ok(())
                        } else {
                            Err(DriverError::Rejected(format!(
                                "{} didn't take the effort {wanted}",
                                Claude.kind_name()
                            )))
                        };
                        let _ = reply.send(taken);
                    }
                }
                if effort != self.effort {
                    self.effort = effort.clone();
                    self.queue.push_back(SessionEvent::EffortChanged {
                        efforts: self.efforts(),
                        effort,
                    });
                }
            }
        }
    }

    /// Starts reading the session's title from its file, as it is after a turn (K109).
    fn read_title(&mut self) {
        let (account, cwd, id) = (
            self.account.clone(),
            self.cwd.clone(),
            self.session_id.clone(),
        );
        self.title_task = Some(tokio::task::spawn_blocking(move || {
            let file = read_session_file(&account, &cwd, &id)?;
            let (head, tail) = head_and_tail(file.content.as_bytes());
            let by_user = custom_title_of(&head, &tail).is_some();
            agent_title_of(&head, &tail).map(|title| (title, by_user))
        }));
    }

    /// The title read after the last turn, with whether it is the user's own name, when there
    /// is one and the pair is not the last one handed out. The same text now named by the user
    /// is new: the core keeps a name the user gave from being replaced by Claude's next title.
    /// Only the user's or Claude's own title: the first prompt, which the caller already shows,
    /// is not a title here.
    async fn new_title(&mut self) -> Option<(String, bool)> {
        let task = self.title_task.as_mut()?;
        let title = task.await.ok().flatten();
        self.title_task = None;
        let title = title.filter(|t| self.title.as_ref() != Some(t))?;
        self.title = Some(title.clone());
        Some(title)
    }

    /// Sends a control request whose answer comes back through `next_event`; returns its
    /// [`Reply`].
    async fn send_pending(
        &mut self,
        request: Value,
        pending: impl FnOnce(tokio::sync::oneshot::Sender<Result<(), DriverError>>) -> Pending,
    ) -> Result<Reply, DriverError> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let id = self.send_request(request).await?;
        self.pending.insert(id, pending(reply));
        Ok(receiver)
    }

    /// Sends a control request and waits for its answer (its `response` object), answering the
    /// CLI's own control requests meanwhile.
    ///
    /// ported from claude-agent-sdk 0.2.190 _internal/query.py _send_control_request and
    /// _read_messages (an `error` answer becomes the error)
    async fn call(&mut self, request: Value) -> Result<Value, DriverError> {
        // When the CLI cannot be written to, it has exited or is about to: its exit is read
        // below.
        let request_id = self.send_request(request).await.ok();
        loop {
            self.flush().await;
            let line = match self.process.next_line_or_exit().await {
                LineOrExit::Line(line) => line,
                LineOrExit::Exited(info) => {
                    return Err(DriverError::Spawn(
                        info.reason().unwrap_or_else(|| "exit code 0".to_string()),
                    ));
                }
            };
            let response = line.get("response");
            let is_answer = line.get("type").and_then(Value::as_str) == Some("control_response")
                && response
                    .and_then(|r| r.get("request_id"))
                    .and_then(Value::as_str)
                    == request_id.as_deref();
            if !is_answer {
                self.take_line(line);
                continue;
            }
            let response = response.unwrap_or(&Value::Null);
            if response.get("subtype").and_then(Value::as_str) == Some("error") {
                let text = response
                    .get("error")
                    .map_or_else(|| "Unknown error".to_string(), control::py_str);
                return Err(DriverError::Protocol(text));
            }
            let data = response.get("response").cloned().unwrap_or(Value::Null);
            self.flush().await;
            return Ok(data);
        }
    }

    /// Sends `initialize`: keeps the models it offers and returns the current mode.
    ///
    /// ported from claude-agent-sdk 0.2.193 _internal/query.py Query.initialize (the request:
    /// the Hub has no agents or other options, so only `subtype` and `hooks`, which hold its
    /// one Stop hook, [`control::hooks`])
    async fn initialize(&mut self) -> Result<Option<String>, DriverError> {
        let data = self
            .call(json!({"subtype": "initialize", "hooks": control::hooks()}))
            .await?;
        let Some(models) = data.get("models").and_then(Value::as_array) else {
            return Err(DriverError::Protocol(
                "initialize response has no models".to_string(),
            ));
        };
        self.models = models
            .iter()
            .filter_map(|model| {
                let value = model.get("value")?.as_str()?.to_string();
                let name = model
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or(&value)
                    .to_string();
                let resolved = model
                    .get("resolvedModel")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let efforts = model
                    .get("supportedEffortLevels")
                    .and_then(Value::as_array)
                    .map(|levels| levels.iter().filter_map(Value::as_str))
                    .map(|levels| levels.map(Choice::effort).collect())
                    .unwrap_or_default();
                Some(Model {
                    value,
                    name,
                    resolved,
                    efforts,
                })
            })
            .collect();
        self.mode = data
            .get("current_permission_mode")
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(self.mode.clone())
    }

    /// The model the CLI starts with and the context it uses, from one `get_context_usage`:
    /// its `model` (a model id such as `claude-opus-5-5`) is the SDK's way to ask which model a
    /// session uses. `initialize` does not say (K14), and without this the model would only be
    /// known once a turn's `system` `init` names it. The usage is [`starting_usage`]. Both are
    /// `None` when the CLI does not answer within [`USAGE_WAIT`] or answers with an error; the
    /// model also when the answer has none: it stays unknown until then. A late answer is
    /// dropped like any answer nobody waits for.
    ///
    /// ported from claude-agent-sdk 0.2.190 client.py get_context_usage (the request) and
    /// types.py ContextUsageResponse (model, totalTokens, rawMaxTokens).
    async fn starting_model(&mut self) -> (Option<String>, Option<(u64, u64)>) {
        let call = self.call(json!({"subtype": "get_context_usage"}));
        let Ok(Ok(data)) = tokio::time::timeout(USAGE_WAIT, call).await else {
            return (None, None);
        };
        let model = data
            .get("model")
            .and_then(Value::as_str)
            .map(|id| pick_model(&self.models, id));
        (model, starting_usage(&data))
    }

    /// The effort the CLI starts with, for the model in use. `None` when it does not answer
    /// within [`USAGE_WAIT`] or answers with an error, as a CLI without `get_settings` does.
    async fn starting_effort(&mut self) -> Option<String> {
        let call = self.call(json!({"subtype": "get_settings"}));
        let settings = tokio::time::timeout(USAGE_WAIT, call).await.ok()?.ok()?;
        self.tells_settings = true;
        self.effort_of(&settings)
    }
}

fn content_of(prompt: &Prompt) -> Value {
    if prompt.pictures.is_empty() {
        return json!(prompt.text);
    }
    let mut blocks: Vec<Value> = prompt
        .pictures
        .iter()
        .map(|picture| {
            json!({"type": "image", "source": {
                "type": "base64",
                "media_type": picture.media_type,
                "data": &*picture.base64,
            }})
        })
        .collect();
    if !prompt.text.is_empty() {
        blocks.push(json!({"type": "text", "text": prompt.text}));
    }
    json!(blocks)
}

/// The context in use of a `get_context_usage` answer, `(used, size)`: `totalTokens` of
/// `rawMaxTokens`. Read the same way at the start and after a compaction. `None` when either is missing or not a non-negative integer, or the size
/// is 0. Not `maxTokens`: the SDK documents it as the maximum less the autocompact buffer,
/// while a turn's `result` gives the raw context window (`contextWindow`), and both reports
/// must be of one measure.
///
/// ported from claude-agent-sdk 0.2.190 types.py ContextUsageResponse (totalTokens,
/// rawMaxTokens), the answer of client.py get_context_usage.
fn starting_usage(data: &Value) -> Option<(u64, u64)> {
    let used = data.get("totalTokens")?.as_u64()?;
    let size = data
        .get("rawMaxTokens")?
        .as_u64()
        .filter(|size| *size > 0)?;
    Some((used, size))
}

/// How long the start waits for the answer to `get_context_usage`, and to `get_settings`.
const USAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The model to show for `id` (a model id): an offered model other than `default` standing
/// for it, then `default` itself, and the id as it is when none does.
fn pick_model(models: &[Model], id: &str) -> String {
    let stands_for = |m: &&Model| m.resolved.as_deref() == Some(id);
    models
        .iter()
        .filter(stands_for)
        .find(|m| m.value != "default")
        .or_else(|| models.iter().find(stands_for))
        .map_or_else(|| id.to_string(), |m| m.value.clone())
}

/// Starts `claude` for a new session or to go on with `spec.resume`: see
/// [`hub_agent_base::session::SessionDriver::start`].
///
/// ported from claude-agent-sdk 0.2.190 _internal/transport/subprocess_cli.py connect and
/// _internal/query.py initialize, as the SDK client's `connect()` runs them.
///
/// The SDK refuses a `.cmd` CLI (`_reject_windows_batch_cli`); the Hub runs it, with Rust's
/// standard library escaping the arguments (DESIGN-04 K11, K13).
pub(super) async fn start(
    ctx: AgentCtx<'_>,
    spec: StartSpec,
) -> Result<Box<dyn LiveSession>, DriverError> {
    let account = account_dir(ctx);
    let (session_id, history) = match &spec.resume {
        Some(id) => {
            if !valid_session_id(id) {
                return Err(DriverError::HistoryMissing);
            }
            let (account, cwd, id_owned) = (account.clone(), spec.cwd.clone(), id.clone());
            // The file may be several MB.
            let transcript =
                tokio::task::spawn_blocking(move || read_history(&account, &cwd, &id_owned))
                    .await
                    .map_err(|e| {
                        DriverError::Protocol(format!("reading the session file failed: {e}"))
                    })??;
            (id.clone(), Some(transcript.items))
        }
        None => (uuid::Uuid::new_v4().to_string(), None),
    };
    let exe = ctx.env.find_cli(&Claude).ok_or(DriverError::CliNotFound)?;
    let launch = match spec.resume {
        Some(_) => Launch::Resume(&session_id),
        None => Launch::New(&session_id),
    };
    let mut cmd = Command::new(exe);
    cmd.args(args(launch, spec.agent_mcp.as_ref(), spec.plugins.as_ref()))
        .current_dir(&spec.cwd);
    let inherited: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let env = child_env(&inherited, ctx.dir, &spec.cwd);
    // Difference from the SDK, on purpose: `options.env` wins over its own `CLAUDE_CODE_ENTRYPOINT`
    // and keeps a `CLAUDECODE` it is given. Here what the Hub sets and removes comes last: the
    // Hub decides the account's folder and the entrypoint, so that no variable moves the
    // conversation to another account, and with `CLAUDECODE` the CLI would take itself to run
    // inside another Claude Code. `CLAUDE_CODE_SDK_READS_SESSION_STATE` follows the same order,
    // where the SDK keeps the one it is given.
    spec.variables.give_to(&mut cmd);
    for key in &env.remove {
        cmd.env_remove(key);
    }
    for (key, value) in &env.set {
        cmd.env(key, value);
    }
    let process = StdioProcess::spawn(cmd).map_err(|e| DriverError::Spawn(e.to_string()))?;
    let mut live = ClaudeLive::new(process, session_id.clone(), account, spec.cwd.clone());
    let mode = live.initialize().await?;
    let (model, usage) = live.starting_model().await;
    live.model = model;
    live.effort = live.starting_effort().await;
    let ready = SessionEvent::Ready {
        agent_session_id: session_id,
        models: live
            .models
            .iter()
            .map(|m| Choice {
                id: m.value.clone(),
                name: m.name.clone(),
            })
            .collect(),
        // From `get_context_usage`: `initialize` does not say which model is in use (K14).
        model: live.model.clone(),
        modes: MODES
            .iter()
            .map(|(id, name)| Choice {
                id: id.to_string(),
                name: name.to_string(),
            })
            .collect(),
        mode,
        efforts: live.efforts(),
        effort: live.effort.clone(),
    };
    live.queue.push_front(ready);
    // Right after `ready` (and before what the CLI sent meanwhile).
    if let Some((used, size)) = usage {
        live.queue.insert(1, SessionEvent::Usage { used, size });
    }
    if let Some(items) = history {
        live.queue.push_front(SessionEvent::History { items });
    }
    Ok(Box::new(live))
}

#[async_trait::async_trait]
impl LiveSession for ClaudeLive {
    fn agent_session_id(&self) -> &str {
        &self.session_id
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        loop {
            self.flush().await;
            if let Some((title, by_user)) = self.new_title().await {
                return Some(SessionEvent::Title { title, by_user });
            }
            if let Some(event) = self.queue.pop_front() {
                if matches!(event, SessionEvent::TurnEnded(_)) {
                    self.read_title();
                }
                return Some(event);
            }
            if self.exited {
                return None;
            }
            match self.process.next_line_or_exit().await {
                LineOrExit::Line(line) => self.take_line(line),
                LineOrExit::Exited(info) => {
                    self.exited = true;
                    // The waiting `Reply`s see their sender dropped: exited.
                    self.pending.clear();
                    return Some(SessionEvent::Exited {
                        reason: info.reason(),
                    });
                }
            }
        }
    }

    /// ported from claude-agent-sdk 0.2.190 client.py ClaudeSDKClient.query (see
    /// [`ClaudeLive::send_user`])
    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError> {
        self.send_user(prompt, None).await?;
        self.in_turn = true;
        self.queue.push_back(SessionEvent::TurnStarted {});
        Ok(())
    }

    /// A user message like any other, also while Claude Code compacts or waits for an answer: it
    /// queues the message itself. Its `uuid` is what the CLI names it by when it is read.
    ///
    /// Without a turn running this starts none: whether the message is read, and so opens one,
    /// is the CLI's to say ([`unread`]). A turn started here would never end if the message is
    /// taken back first.
    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        let uuid = uuid::Uuid::new_v4().to_string();
        self.send_user(prompt, Some(&uuid)).await?;
        self.unread.push_back(unread::Unread {
            uuid,
            prompt_id: prompt_id.to_string(),
            after_turn: !self.in_turn,
            stopped: false,
        });
        Ok(())
    }

    /// `force` false: `background_tasks`, which moves the commands and sub-agents the turn waits
    /// for to the background, so the agent goes on and reads. `force` true: `interrupt` with
    /// `send_now`, which stops the step and starts on the unread prompts at once; the `result`
    /// of what it stopped does not end the turn ([`unread::StepStop`]).
    ///
    /// Both are the Hub's own, not in claude-agent-sdk (0.2.205), whose Query.interrupt sends
    /// only the `subtype`: written from the recordings of Claude Code 2.1.356.
    async fn send_now(&mut self, force: bool) -> Result<Reply, DriverError> {
        if self.exited {
            return Err(DriverError::Exited);
        }
        if self.unread.is_empty() {
            let (reply, receiver) = tokio::sync::oneshot::channel();
            let _ = reply.send(Ok(()));
            return Ok(receiver);
        }
        self.close_requests().await?;
        if !force {
            let request = json!({"subtype": "background_tasks"});
            return self.send_pending(request, Pending::ToBackground).await;
        }
        let request = json!({"subtype": "interrupt", "send_now": true});
        let reply = self.send_pending(request, Pending::StopStep).await?;
        // Asked again, what the first one stopped is still not the turn's end.
        if self.step_stop == unread::StepStop::No {
            self.step_stop = unread::StepStop::Asked;
        }
        Ok(reply)
    }

    fn can_send_now(&self) -> bool {
        true
    }

    /// `compact`: the user message `/compact` or `/compact <instruction>`, which Claude Code
    /// runs as its own command (it summarizes the conversation, then ends the turn with a
    /// `result`). Then `TurnStarted` and `CompactStarted` manual; the CLI's signals of the
    /// compaction become its end ([`ClaudeLive::take_system`], `result`).
    ///
    /// ported from claude-agent-sdk 0.2.190 client.py ClaudeSDKClient.query (see
    /// [`ClaudeLive::send_user`]): the command is a plain user message; telling it apart is
    /// the Hub's own (ADR-21-1).
    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        match cmd {
            HubCommand::Compact { .. } => {
                let command = Prompt::from(command::text_of(cmd).as_str());
                self.send_user(&command, None).await?;
                self.in_turn = true;
                self.manual = Some(Manual::default());
                self.queue.push_back(SessionEvent::TurnStarted {});
                self.queue.push_back(SessionEvent::CompactStarted {
                    trigger: Trigger::Manual,
                });
                Ok(())
            }
        }
    }

    /// The requests still waiting are not refused by the Hub: the CLI cancels them
    /// (`control_cancel_request`), which closes them (K128).
    ///
    /// ported from claude-agent-sdk 0.2.205 _internal/query.py Query.interrupt (the request;
    /// the wait for its answer is the caller's). Where it differs: with prompts unread it adds
    /// `cancel_queued`, which the SDK does not send. It makes Claude Code give them up too, or it
    /// would go on with them right after the Stop; it names each in a `cancelled`
    /// `command_lifecycle` and in the answer's `cancelled` (Claude Code 2.1.356, recorded).
    ///
    /// Only then, because it also drops the notices of finished background work that Claude Code
    /// has not read yet, and the agent never hears of that work. A plain interrupt keeps them.
    /// With prompts unread they are lost: a known limit, from the protocol text inside Claude
    /// Code 2.1.356, never recorded.
    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        let mut request = json!({"subtype": "interrupt"});
        if !self.unread.is_empty() {
            request["cancel_queued"] = json!(true);
        }
        let reply = self.send_pending(request, Pending::Interrupt).await?;
        if self.in_turn {
            self.interrupted = true;
        }
        for prompt in &mut self.unread {
            prompt.stopped = true;
        }
        Ok(reply)
    }

    /// ported from claude-agent-sdk 0.2.193 _internal/query.py Query.stop_task (the request; the
    /// wait for its answer is the caller's, as for `interrupt`: the SDK's
    /// `_send_control_request` waits itself, 60 seconds by default, while the Hub returns the
    /// [`Reply`] and the core waits up to 8 seconds, as no method here keeps a timer). The turn
    /// goes on: stopping one task is not an interrupt (`in_turn` and `interrupted` stay as they
    /// are).
    async fn stop_task(&mut self, task_id: &str) -> Result<Reply, DriverError> {
        self.send_pending(
            json!({"subtype": "stop_task", "task_id": task_id}),
            Pending::StopTask,
        )
        .await
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError> {
        let Some(asked) = self.requests.get(request_id) else {
            return Err(DriverError::Protocol(format!(
                "no pending request {request_id}"
            )));
        };
        let (response, label) =
            control::answer_response(asked, &answer).map_err(DriverError::Protocol)?;
        let line = control::success(&asked.request_id, response);
        self.process.send_line(&line).await?;
        self.requests.remove(request_id);
        self.queue.push_back(SessionEvent::RequestClosed {
            request_id: request_id.to_string(),
            outcome: RequestOutcome::Answered,
            label: Some(label),
            by: None,
        });
        Ok(())
    }

    async fn refuse(&mut self, request_id: &str, words: &str) -> Result<(), DriverError> {
        let Some(asked) = self.requests.get(request_id) else {
            return Err(DriverError::Protocol(format!(
                "no pending request {request_id}"
            )));
        };
        let line = control::success(&asked.request_id, control::replied(asked, words));
        self.process.send_line(&line).await?;
        self.requests.remove(request_id);
        self.queue.push_back(SessionEvent::RequestClosed {
            request_id: request_id.to_string(),
            outcome: RequestOutcome::Answered,
            label: Some(REPLIED.to_string()),
            by: None,
        });
        Ok(())
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py Query.set_model (the request;
    /// the wait for its answer is the caller's)
    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError> {
        if self.models.is_empty() {
            return Err(DriverError::Rejected(format!(
                "{} doesn't support switching models",
                Claude.kind_name()
            )));
        }
        let owned = model.to_string();
        self.send_pending(json!({"subtype": "set_model", "model": model}), |reply| {
            Pending::Model(reply, owned)
        })
        .await
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py Query.set_permission_mode (the
    /// request; the wait for its answer is the caller's)
    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        let owned = mode.to_string();
        let request = json!({"subtype": "set_permission_mode", "mode": mode});
        self.send_pending(request, |reply| Pending::Mode(reply, owned))
            .await
    }

    /// The control request `apply_flag_settings`, then `get_settings` once it is answered: it
    /// answers with success to any value, so only the effort read back tells whether it was
    /// taken. One of the user's environment variables can hold the effort where it is. Taken
    /// during a turn too, which goes on. Neither is in claude-agent-sdk (0.2.205):
    /// their shapes are the ones Claude Code 2.1.358 took and answered.
    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let owned = effort.to_string();
        let request = json!({
            "subtype": "apply_flag_settings",
            "settings": {"effortLevel": effort},
        });
        self.send_pending(request, |reply| Pending::Effort(reply, owned))
            .await
    }

    /// The control request `rename_session`, as Claude Code 2.1.346 took and answered it in a
    /// recording (the SDK, 0.2.193, has no such request). Not the SDK's way to rename, which
    /// appends a `custom-title` line to the session's file (see `rename.rs`), on purpose: a
    /// running CLI holds the name itself and writes it into the file again at the end of each
    /// turn (as in the recording). It takes in a name another process appended only when it
    /// next reads the end of the file (the SDK and the CLI say: after about 32 KB of its own
    /// writes, or at a compaction), so until then the old name it writes again is the last line
    /// and wins. Asking the CLI changes the name at once. It answers at once, during a turn
    /// too, and the turn goes on (`in_turn` and `interrupted` stay as they are). Its
    /// `session_title_changed` message is skipped like any `system` message not known, and a
    /// success makes no event: the name comes back with `by_user` when the file is read after
    /// the next turn.
    async fn rename(&mut self, title: &str) -> Result<Option<Reply>, DriverError> {
        let request = json!({
            "subtype": "rename_session",
            "title": title,
            "source": "host",
            "session_id": self.session_id,
        });
        self.send_pending(request, Pending::Rename).await.map(Some)
    }

    async fn close(&mut self) {
        self.process.close_stdin();
    }

    fn kill(&mut self) {
        self.process.kill();
    }
}
