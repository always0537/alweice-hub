//! agy sends no sign that it has read a prompt, so it is told from the steps of its output:
//! text and thoughts (if any) under one `messageId`, a `usage_update` with `turnUsage`, then the
//! `tool_call`s of that step. Each step sees the prompts that came before it started.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::background::forwarded;

#[derive(Default)]
pub(super) struct Reading {
    unread: Vec<Unread>,
    messages: HashSet<String>,
    calls: HashMap<String, Call>,
}

struct Unread {
    prompt_id: String,
    in_step: bool,
}

struct Call {
    since: Instant,
    wait: Option<Duration>,
}

impl Call {
    fn holds_agy(&self) -> bool {
        self.wait.is_none_or(|wait| self.since.elapsed() < wait)
    }
}

impl Reading {
    pub(super) fn sent(&mut self, prompt_id: &str) {
        let in_step = !self.calls.values().any(Call::holds_agy);
        self.unread.push(Unread {
            prompt_id: prompt_id.to_string(),
            in_step,
        });
    }

    pub(super) fn remove(&mut self, prompt_id: &str) -> bool {
        let before = self.unread.len();
        self.unread.retain(|unread| unread.prompt_id != prompt_id);
        self.unread.len() < before
    }

    pub(super) fn end_turn(&mut self) -> Vec<String> {
        for call in self.calls.values_mut() {
            call.wait = Some(Duration::ZERO);
        }
        self.unread.drain(..).map(|u| u.prompt_id).collect()
    }

    pub(super) fn take(&mut self, update: &Value) -> Vec<String> {
        let field = |key: &str| update.get(key).and_then(Value::as_str);
        match field("sessionUpdate") {
            Some("agent_message_chunk" | "agent_thought_chunk") => {
                if let Some(id) = field("messageId")
                    && self.messages.insert(id.to_string())
                {
                    return self.step_seen();
                }
            }
            Some("usage_update") if ends_step(update) => {
                let read = self.step_seen();
                for unread in &mut self.unread {
                    unread.in_step = false;
                }
                return read;
            }
            Some("tool_call" | "tool_call_update") => self.take_call(update),
            _ => {}
        }
        Vec::new()
    }

    fn step_seen(&mut self) -> Vec<String> {
        let read = self.unread.iter().take_while(|u| !u.in_step).count();
        self.unread.drain(..read).map(|u| u.prompt_id).collect()
    }

    fn take_call(&mut self, update: &Value) {
        let field = |key: &str| update.get(key).and_then(Value::as_str);
        let Some(id) = field("toolCallId") else {
            return;
        };
        match field("status") {
            Some("completed" | "failed") => {
                self.calls.remove(id);
            }
            // A timer stays `in_progress` until it fires, and agy goes on at once.
            Some("pending" | "in_progress")
                if !forwarded(id) && field("name") != Some("schedule") =>
            {
                let wait = update
                    .get("rawInput")
                    .and_then(|input| input.get("WaitMsBeforeAsync"))
                    .and_then(Value::as_u64)
                    .map(Duration::from_millis);
                let call = self.calls.entry(id.to_string()).or_insert_with(|| Call {
                    since: Instant::now(),
                    wait,
                });
                call.wait = call.wait.or(wait);
            }
            _ => {}
        }
    }
}

/// The `usage_update` at the start of a turn has no `turnUsage`.
pub(super) fn ends_step(update: &Value) -> bool {
    update
        .pointer("/_meta/antigravity/turnUsage")
        .is_some_and(|usage| !usage.is_null())
}
