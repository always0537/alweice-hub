//! When agy has read a prompt it got while it works. agy sends no sign of it, so it is told from
//! the steps agy's output is made of: text and thoughts (if any) under one `messageId`, then a
//! `usage_update` with `turnUsage`, then the `tool_call`s of that step. Each step sees the
//! prompts that came before it started.
//!
//! When it is unclear whether a step started before or after a prompt came, the prompt counts as
//! unread for one step more: told late is harmless, told early is wrong.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::background::forwarded;

/// The steps of agy's output and the prompts it has not read yet.
#[derive(Default)]
pub(super) struct Reading {
    /// In the order they were written to agy.
    unread: Vec<Unread>,
    /// Every `messageId` seen.
    messages: HashSet<String>,
    /// The tool calls agy may be waiting for, by `toolCallId`.
    calls: HashMap<String, Call>,
}

struct Unread {
    prompt_id: String,
    /// agy may have been making a step when it got the prompt, and that step, which does not see
    /// it, has not ended.
    in_step: bool,
}

/// A tool call that has not ended.
struct Call {
    since: Instant,
    /// How long agy waits for it before it goes on with its next step; `None`: to its end.
    wait: Option<Duration>,
}

impl Call {
    fn holds_agy(&self) -> bool {
        self.wait.is_none_or(|wait| self.since.elapsed() < wait)
    }
}

impl Reading {
    /// A prompt is about to be written to agy.
    pub(super) fn sent(&mut self, prompt_id: &str) {
        let in_step = !self.calls.values().any(Call::holds_agy);
        self.unread.push(Unread {
            prompt_id: prompt_id.to_string(),
            in_step,
        });
    }

    /// Takes a prompt out; whether it was unread.
    pub(super) fn remove(&mut self, prompt_id: &str) -> bool {
        let before = self.unread.len();
        self.unread.retain(|unread| unread.prompt_id != prompt_id);
        self.unread.len() < before
    }

    /// The turn ended: the prompts still unread, in order. A call still open is in the
    /// background now; it is kept, or its next update would make it look new.
    pub(super) fn end_turn(&mut self) -> Vec<String> {
        for call in self.calls.values_mut() {
            call.wait = Some(Duration::ZERO);
        }
        self.unread.drain(..).map(|u| u.prompt_id).collect()
    }

    /// Takes in one update: the prompts it shows agy had read before it, in order.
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

    /// agy has started a step: it has read every prompt but those that came while it may have
    /// been making this very step, and those after them: agy reads in order.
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

/// Whether a `usage_update` ends a step: the one at the start of a turn has no `turnUsage`.
pub(super) fn ends_step(update: &Value) -> bool {
    update
        .pointer("/_meta/antigravity/turnUsage")
        .is_some_and(|usage| !usage.is_null())
}
