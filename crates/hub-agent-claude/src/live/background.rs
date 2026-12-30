//! As Claude Code 2.1.345 sends it: `background_tasks_changed` comes a line before the same task's
//! `task_started`; a monitor is a `local_bash` task too, told apart only by the `tool_use_id` of
//! its `task_started`; the schedules are only in the Stop hook's input (`session_crons`), and no
//! control request removes one. `local_workflow` was never recorded and is taken as a sub-agent.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use hub_agent_base::session::{BackgroundItem, BackgroundKind};
use serde_json::Value;

#[cfg(test)]
mod tests;

/// ported from claude-agent-sdk 0.2.193 _internal/query.py DEFERRING_TASK_TYPES
const SUBAGENT_TASK_TYPES: [&str; 2] = ["local_agent", "local_workflow"];

const SHELL_TASK_TYPE: &str = "local_bash";

/// ported from claude-agent-sdk 0.2.193 types.py TERMINAL_TASK_STATUSES
const TERMINAL_TASK_STATUSES: [&str; 4] = ["completed", "failed", "stopped", "killed"];

const MONITOR_TOOL: &str = "Monitor";

pub(super) fn now_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

#[derive(Debug, Clone)]
struct Known {
    kind: BackgroundKind,
    description: String,
    started_at: i64,
}

#[derive(Debug, Default)]
pub(super) struct Work {
    monitor_calls: HashSet<String>,
    known: HashMap<String, Known>,
    background: Vec<String>,
    foreground: Vec<String>,
    crons: Vec<BackgroundItem>,
    sent: Vec<BackgroundItem>,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl Work {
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

    /// ported from claude-agent-sdk 0.2.193 _internal/message_parser.py parse_message (the fields
    /// of `task_started`, `task_updated`, `task_notification`) and _internal/query.py
    /// _track_task_lifecycle (what starts and ends a task)
    ///
    /// Differences, on purpose:
    /// 1. `uuid`, `session_id` and `description` are not required (the SDK raises
    ///    `MessageParseError`): only the fields read here are needed.
    /// 2. The SDK tracks only sub-agents, to know when to close stdin; the Hub also shows shells
    ///    and monitors.
    /// 3. `background_tasks_changed` is read, which the SDK does not: it is the only list of the
    ///    background shells, monitors and the sub-agents waiting for their own tasks.
    /// 4. A `task_started` for a known task keeps its start: `background_tasks_changed` came first
    ///    with its `start_time`.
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

    fn task_ended(&mut self, message: &Value) {
        if let Some(id) = message.get("task_id").and_then(Value::as_str) {
            self.foreground.retain(|f| f != id);
        }
    }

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

    /// The SDK (0.2.193, _internal/query.py _handle_control_request) hands on a hook's input as it
    /// is and has no type for `session_crons`: the fields are Claude Code 2.1.345's.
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
                    stoppable: false,
                })
            })
            .collect();
    }

    pub(super) fn turn_ended(&mut self) {
        self.foreground.clear();
    }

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

    pub(super) fn changed(&mut self) -> Option<Vec<BackgroundItem>> {
        let list = self.list();
        if list == self.sent {
            return None;
        }
        self.sent = list.clone();
        Some(list)
    }
}
