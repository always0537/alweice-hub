//! Codex never says what runs in the background, and cannot tell a command the model waits on
//! from one it left running.

use hub_agent_base::session::{BackgroundItem, BackgroundKind};
use serde_json::Value;

const COMMAND: &str = "commandExecution";
const SUBAGENT: &str = "subAgentActivity";

#[derive(Debug)]
struct Command {
    item_id: String,
    thread_id: String,
    turn_id: String,
    description: String,
    started_at: i64,
    /// Codex's session id, not an OS pid; `None` while the command waits for approval.
    process_id: Option<String>,
    stopping: bool,
}

#[derive(Debug)]
struct Child {
    thread_id: String,
    agent_path: Option<String>,
    turn: Option<(String, i64)>,
}

#[derive(Debug, Default)]
pub(super) struct Tracker {
    turn: Option<String>,
    commands: Vec<Command>,
    children: Vec<Child>,
    ignored: Vec<String>,
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn description(item: &Value) -> String {
    item.get("commandActions")
        .and_then(|actions| actions.get(0))
        .and_then(|action| str_field(action, "command"))
        .or_else(|| str_field(item, "command"))
        .unwrap_or_default()
        .to_string()
}

impl Tracker {
    fn child(&self, thread_id: &str) -> Option<&Child> {
        self.children.iter().find(|c| c.thread_id == thread_id)
    }

    fn child_mut(&mut self, thread_id: &str) -> Option<&mut Child> {
        self.children.iter_mut().find(|c| c.thread_id == thread_id)
    }

    fn is_ignored(&self, thread_id: &str) -> bool {
        self.ignored.iter().any(|t| t == thread_id)
    }

    fn shown_by_subagent(&self, command: &Command) -> bool {
        self.child(&command.thread_id)
            .is_some_and(|child| child.turn.is_some())
    }

    pub fn turn_started(&mut self, turn_id: &str) {
        self.turn = Some(turn_id.to_string());
    }

    pub fn turn_completed(&mut self, turn_id: &str) -> bool {
        let before = self.items();
        if self.turn.as_deref() == Some(turn_id) {
            self.turn = None;
        }
        before != self.items()
    }

    pub fn item_started(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        item: &Value,
        now_ms: i64,
    ) -> bool {
        let before = self.items();
        match str_field(item, "type") {
            Some(COMMAND) if !self.is_ignored(thread_id) => {
                self.command_started(thread_id, turn_id, item, now_ms)
            }
            Some(SUBAGENT) => self.subagent_started(thread_id, item),
            _ => {}
        }
        before != self.items()
    }

    fn command_started(&mut self, thread_id: &str, turn_id: &str, item: &Value, now_ms: i64) {
        let Some(item_id) = str_field(item, "id") else {
            return;
        };
        if self.commands.iter().any(|c| c.item_id == item_id) {
            return;
        }
        self.commands.push(Command {
            item_id: item_id.to_string(),
            thread_id: thread_id.to_string(),
            turn_id: turn_id.to_string(),
            description: description(item),
            started_at: now_ms,
            process_id: str_field(item, "processId").map(str::to_string),
            stopping: false,
        });
    }

    fn subagent_started(&mut self, thread_id: &str, item: &Value) {
        if str_field(item, "kind") != Some("started") {
            return;
        }
        let Some(child_id) = str_field(item, "agentThreadId") else {
            return;
        };
        if self.child(child_id).is_some() || self.is_ignored(child_id) {
            return;
        }
        if self.child(thread_id).is_some() || self.is_ignored(thread_id) {
            self.ignored.push(child_id.to_string());
            return;
        }
        self.children.push(Child {
            thread_id: child_id.to_string(),
            agent_path: str_field(item, "agentPath").map(str::to_string),
            turn: None,
        });
    }

    pub fn item_completed(&mut self, thread_id: &str, item: &Value) -> bool {
        if str_field(item, "type") != Some(COMMAND) {
            return false;
        }
        let Some(item_id) = str_field(item, "id") else {
            return false;
        };
        let before = self.items();
        self.commands
            .retain(|c| !(c.item_id == item_id && c.thread_id == thread_id));
        before != self.items()
    }

    pub fn child_turn_started(&mut self, thread_id: &str, turn_id: &str, now_ms: i64) -> bool {
        let before = self.items();
        if let Some(child) = self.child_mut(thread_id) {
            child.turn = Some((turn_id.to_string(), now_ms));
        }
        before != self.items()
    }

    pub fn child_turn_completed(&mut self, thread_id: &str) -> bool {
        let before = self.items();
        if let Some(child) = self.child_mut(thread_id) {
            child.turn = None;
        }
        before != self.items()
    }

    pub fn mark_stopping(&mut self, thread_id: &str, turn_id: &str) -> Vec<String> {
        self.commands
            .iter_mut()
            .filter(|c| c.thread_id == thread_id && c.turn_id == turn_id && !c.stopping)
            .map(|c| {
                c.stopping = true;
                c.item_id.clone()
            })
            .collect()
    }

    pub fn stop_failed(&mut self, item_id: &str) -> bool {
        let before = self.items();
        if let Some(command) = self.commands.iter_mut().find(|c| c.item_id == item_id) {
            command.stopping = false;
        }
        before != self.items()
    }

    pub fn items(&self) -> Vec<BackgroundItem> {
        if self.turn.is_some() {
            return Vec::new();
        }
        let commands = self
            .commands
            .iter()
            .filter(|c| !c.stopping && !self.shown_by_subagent(c))
            .map(|c| BackgroundItem {
                id: c.item_id.clone(),
                kind: BackgroundKind::Shell,
                description: c.description.clone(),
                started_at: Some(c.started_at),
                stoppable: true,
            });
        let subagents = self.children.iter().filter_map(|c| {
            let (_, started_at) = c.turn.as_ref()?;
            Some(BackgroundItem {
                id: c.thread_id.clone(),
                kind: BackgroundKind::Subagent,
                description: c.agent_path.clone().unwrap_or_default(),
                started_at: Some(*started_at),
                stoppable: true,
            })
        });
        commands.chain(subagents).collect()
    }

    pub fn process_id(&self, item_id: &str) -> Option<String> {
        self.commands
            .iter()
            .find(|c| c.item_id == item_id)
            .and_then(|c| c.process_id.clone())
    }

    /// A child conversation's command is stopped through its own thread, not the main one.
    pub fn thread_of(&self, item_id: &str) -> Option<String> {
        self.commands
            .iter()
            .find(|c| c.item_id == item_id)
            .map(|c| c.thread_id.clone())
    }

    pub fn child_turn(&self, thread_id: &str) -> Option<String> {
        self.child(thread_id)?
            .turn
            .as_ref()
            .map(|(id, _)| id.clone())
    }

    pub fn agent_path(&self, thread_id: &str) -> Option<String> {
        self.child(thread_id)?.agent_path.clone()
    }
}

#[cfg(test)]
mod tests;
