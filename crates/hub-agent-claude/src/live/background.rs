//! The background work of a live Claude session (DESIGN-19 D2–D4): background and foreground
//! sub-agents, background shells, monitors and schedules, gathered from the stream and the
//! Stop hook, and handed out as a whole list whenever it changes.
//!
//! What Claude Code 2.1.345 sends (the PRD-19 recordings):
//! - `system` `task_started` (`task_id`, `tool_use_id`, `description`, `is_backgrounded`,
//!   `task_type`), `task_updated` (`patch.status`) and `task_notification` for each task;
//! - `system` `background_tasks_changed`: `tasks` (each with `task_id`, `task_type`,
//!   `description`, `start_time` in Unix milliseconds) and `waiting_task_ids`, all the
//!   background work there is; it comes a line before the same task's `task_started`;
//! - a monitor is a `local_bash` task too: only its `task_started`'s `tool_use_id`, the id of
//!   a `Monitor` tool call, tells it apart;
//! - the schedules only in the Stop hook's input, `session_crons`.
//!
//! Every task listed can be stopped (`stop_task`): Claude Code 2.1.345 stopped background
//! shells, monitors, background and foreground sub-agents and a sub-agent's own shells (the
//! PRD-20 recordings); `local_workflow` was not recorded and is taken as a sub-agent. A
//! schedule cannot: no control request removes one.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use hub_agent_base::session::{BackgroundItem, BackgroundKind};
use serde_json::Value;

#[cfg(test)]
mod tests;

/// The task types that are sub-agents.
///
/// ported from claude-agent-sdk 0.2.193 _internal/query.py DEFERRING_TASK_TYPES (the delegated
/// agent work it tracks)
const SUBAGENT_TASK_TYPES: [&str; 2] = ["local_agent", "local_workflow"];

/// The task type of a shell (and of a monitor).
const SHELL_TASK_TYPE: &str = "local_bash";

/// The `patch.status` values of a `task_updated` that end a task.
///
/// ported from claude-agent-sdk 0.2.193 types.py TERMINAL_TASK_STATUSES
const TERMINAL_TASK_STATUSES: [&str; 4] = ["completed", "failed", "stopped", "killed"];

/// The name of the tool whose calls start monitors.
const MONITOR_TOOL: &str = "Monitor";

/// Now, in Unix milliseconds (0 before 1970, the largest `i64` past it).
pub(super) fn now_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

/// What is known of a task.
#[derive(Debug, Clone)]
struct Known {
    kind: BackgroundKind,
    description: String,
    started_at: i64,
}

/// The background work and what it is gathered from. See the module documentation.
#[derive(Debug, Default)]
pub(super) struct Work {
    /// The ids of the `Monitor` tool calls not yet matched by a task's `tool_use_id`, the
    /// sub-agents' among them.
    monitor_calls: HashSet<String>,
    /// Every task seen, by task id; kept when it ends.
    known: HashMap<String, Known>,
    /// The background tasks: the ids of the last `background_tasks_changed`.
    background: Vec<String>,
    /// The foreground sub-agents running.
    foreground: Vec<String>,
    /// The schedules of the last Stop hook.
    crons: Vec<BackgroundItem>,
    /// The list handed out last.
    sent: Vec<BackgroundItem>,
}

/// A string field of `value`, or `""` when it is missing or not a string.
fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl Work {
    /// The kind of a task of `task_type`, started by the tool call `tool_use_id`; `None` for a
    /// type the list does not hold. A shell started by a `Monitor` call is a monitor, and that
    /// call is no longer waited for.
    fn kind_of(
        &mut self,
        task_type: Option<&str>,
        tool_use_id: Option<&str>,
    ) -> Option<BackgroundKind> {
        let task_type = task_type?;
        if SUBAGENT_TASK_TYPES.contains(&task_type) {
            return Some(BackgroundKind::Subagent);
        }
        if task_type != SHELL_TASK_TYPE {
            return None;
        }
        match tool_use_id {
            Some(id) if self.monitor_calls.remove(id) => Some(BackgroundKind::Monitor),
            _ => Some(BackgroundKind::Shell),
        }
    }

    /// An `assistant` message, a sub-agent's too: keeps the ids of its `Monitor` tool calls.
    ///
    /// The Hub's own rule (DESIGN-19 D2): the SDK has no notion of monitors; a monitor's task
    /// is a `local_bash` one, told apart only by the tool call that started it (Claude Code
    /// 2.1.345 recording).
    pub(super) fn take_assistant(&mut self, message: &Value) {
        let blocks = message
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_use")
                || block.get("name").and_then(Value::as_str) != Some(MONITOR_TOOL)
            {
                continue;
            }
            if let Some(id) = block.get("id").and_then(Value::as_str) {
                self.monitor_calls.insert(id.to_string());
            }
        }
    }

    /// A `system` message: `task_started`, `task_updated`, `task_notification` and
    /// `background_tasks_changed` change the work; the others are skipped. `now_ms` is when it
    /// was read, the start of a task first seen without a `start_time`.
    ///
    /// ported from claude-agent-sdk 0.2.193 _internal/message_parser.py parse_message (the
    /// fields of `task_started`, `task_updated`, `task_notification`: `patch` not an object
    /// is `{}`) and _internal/query.py _track_task_lifecycle (a `task_started` of a
    /// [`SUBAGENT_TASK_TYPES`] type starts it; `task_notification`, or a `task_updated` whose
    /// `patch.status` is in [`TERMINAL_TASK_STATUSES`], ends it). Where the Hub differs:
    /// 1. `uuid` and `session_id` are not required (the SDK raises `MessageParseError`
    ///    without them), nor `description` (`""` when missing): only the fields read here are
    ///    needed, and a message not understood leaves the list as it is (DESIGN-19 I1);
    /// 2. the SDK tracks only sub-agents, to know when to close stdin; the Hub also keeps
    ///    shells and monitors, and only the foreground sub-agents from these messages: the
    ///    background ones come from `background_tasks_changed`;
    /// 3. `background_tasks_changed` is read, which the SDK deliberately does not (its
    ///    `_track_task_lifecycle` docstring): it is the only list of the background shells,
    ///    monitors and of the sub-agents waiting for their own tasks (`waiting_task_ids`), and
    ///    the latest one replaces the background tasks as a whole (DESIGN-19 D2; the fields
    ///    of the Claude Code 2.1.345 recording);
    /// 4. a `task_started` for a task already known keeps its start (a
    ///    `background_tasks_changed` came first with its `start_time`) and takes its kind and
    ///    description.
    pub(super) fn take_system(&mut self, message: &Value, now_ms: i64) {
        match message.get("subtype").and_then(Value::as_str) {
            Some("task_started") => self.task_started(message, now_ms),
            Some("task_updated") => {
                let status = message
                    .get("patch")
                    .filter(|patch| patch.is_object())
                    .and_then(|patch| patch.get("status"))
                    .and_then(Value::as_str);
                if status.is_some_and(|s| TERMINAL_TASK_STATUSES.contains(&s)) {
                    self.task_ended(message);
                }
            }
            Some("task_notification") => self.task_ended(message),
            Some("background_tasks_changed") => self.tasks_changed(message, now_ms),
            _ => {}
        }
    }

    fn task_started(&mut self, message: &Value, now_ms: i64) {
        let Some(id) = message.get("task_id").and_then(Value::as_str) else {
            return;
        };
        let task_type = message.get("task_type").and_then(Value::as_str);
        let tool_use_id = message.get("tool_use_id").and_then(Value::as_str);
        let Some(kind) = self.kind_of(task_type, tool_use_id) else {
            return;
        };
        let description = text(message, "description");
        match self.known.get_mut(id) {
            Some(known) => {
                known.kind = kind;
                known.description = description;
            }
            None => {
                self.known.insert(
                    id.to_string(),
                    Known {
                        kind,
                        description,
                        started_at: now_ms,
                    },
                );
            }
        }
        let backgrounded = message.get("is_backgrounded").and_then(Value::as_bool) == Some(true);
        if !backgrounded
            && kind == BackgroundKind::Subagent
            && !self.foreground.iter().any(|f| f == id)
        {
            self.foreground.push(id.to_string());
        }
    }

    /// A task ended: it is no longer a foreground sub-agent.
    fn task_ended(&mut self, message: &Value) {
        if let Some(id) = message.get("task_id").and_then(Value::as_str) {
            self.foreground.retain(|f| f != id);
        }
    }

    /// A `background_tasks_changed`: its `tasks` and `waiting_task_ids` are the background
    /// tasks now. Without a `tasks` list it is skipped.
    fn tasks_changed(&mut self, message: &Value, now_ms: i64) {
        let Some(tasks) = message.get("tasks").and_then(Value::as_array) else {
            return;
        };
        let mut background = Vec::new();
        for task in tasks {
            let Some(id) = task.get("task_id").and_then(Value::as_str) else {
                continue;
            };
            let start = task.get("start_time").and_then(Value::as_i64);
            match self.known.get_mut(id) {
                Some(known) => {
                    if let Some(start) = start {
                        known.started_at = start;
                    }
                }
                None => {
                    let task_type = task.get("task_type").and_then(Value::as_str);
                    // No `tool_use_id` here: a monitor is a shell until its `task_started`.
                    if let Some(kind) = self.kind_of(task_type, None) {
                        self.known.insert(
                            id.to_string(),
                            Known {
                                kind,
                                description: text(task, "description"),
                                started_at: start.unwrap_or(now_ms),
                            },
                        );
                    }
                }
            }
            background.push(id.to_string());
        }
        let waiting = message
            .get("waiting_task_ids")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        background.extend(waiting.iter().filter_map(Value::as_str).map(str::to_string));
        self.background = background;
    }

    /// The input of the Stop hook: its `session_crons` are the schedules now. Without
    /// `session_crons` there are none; when it is not a list they stay as they were.
    ///
    /// The Hub's own rule (DESIGN-19 D2, ADR-19-1): the SDK hands a hook's input to the
    /// callback as it is (_internal/query.py _handle_control_request, claude-agent-sdk
    /// 0.2.193) and has no type for `session_crons`; the fields (`id`, `prompt`) are the
    /// Claude Code 2.1.345 recording's. A schedule's start is not known.
    ///
    /// A schedule is not `stoppable`, also the Hub's own rule (PRD-20 ADR-20-1: the adapter
    /// tells, item by item, what can be stopped; the SDK has no such notion): no control
    /// request removes a schedule.
    pub(super) fn take_stop_hook(&mut self, input: &Value) {
        let crons = match input.get("session_crons") {
            None => &[][..],
            Some(Value::Array(crons)) => crons.as_slice(),
            Some(_) => return,
        };
        self.crons = crons
            .iter()
            .filter_map(|cron| {
                let id = cron.get("id").and_then(Value::as_str)?;
                Some(BackgroundItem {
                    id: id.to_string(),
                    kind: BackgroundKind::Scheduled,
                    description: text(cron, "prompt"),
                    started_at: None,
                    // A schedule cannot be stopped (see above).
                    stoppable: false,
                })
            })
            .collect();
    }

    /// A turn's `result`: no foreground work outlives its turn.
    pub(super) fn turn_ended(&mut self) {
        self.foreground.clear();
    }

    /// The work now (DESIGN-19 D4): the background and foreground tasks, each once, by start
    /// then id; then the schedules by id.
    ///
    /// Every task is `stoppable`, the Hub's own rule (PRD-20 ADR-20-1: the adapter tells, item
    /// by item, what can be stopped; the SDK has no such notion): only sub-agents, shells and
    /// monitors are listed here ([`Self::kind_of`]), and Claude Code 2.1.345 stopped each of
    /// them with `stop_task` (the PRD-20 recordings). `local_workflow` was not recorded and is
    /// taken as a sub-agent.
    fn list(&self) -> Vec<BackgroundItem> {
        let mut seen = HashSet::new();
        let mut tasks: Vec<BackgroundItem> = self
            .background
            .iter()
            .chain(&self.foreground)
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| {
                let known = self.known.get(id)?;
                Some(BackgroundItem {
                    id: id.clone(),
                    kind: known.kind,
                    description: known.description.clone(),
                    started_at: Some(known.started_at),
                    stoppable: true,
                })
            })
            .collect();
        tasks.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        let mut crons = self.crons.clone();
        crons.sort_by(|a, b| a.id.cmp(&b.id));
        tasks.extend(crons);
        tasks
    }

    /// The work now, when it is not what was handed out last (DESIGN-19 D3); it is then
    /// taken as handed out.
    pub(super) fn changed(&mut self) -> Option<Vec<BackgroundItem>> {
        let list = self.list();
        if list == self.sent {
            return None;
        }
        self.sent = list.clone();
        Some(list)
    }
}
