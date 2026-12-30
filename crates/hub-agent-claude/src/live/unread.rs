//! The SDK (0.2.205) has none of this: it reads `command_lifecycle` only to count the prompts no
//! `result` has answered. As Claude Code 2.1.356 prints it: `command_lifecycle` names the prompt's
//! `uuid` as `command_uuid`; it is `queued`, `started` when the agent reads it, then `completed`,
//! or `cancelled` or `discarded` when given up. With `--replay-user-messages` the prompt itself
//! comes back (`isReplay`) before its `started` in the middle of a turn, after it when it opens
//! one.

use hub_agent_base::session::{SessionEvent, TurnEnd};
use serde_json::Value;

use super::{ClaudeLive, Pending};

/// Claude Code can give a prompt up without saying why (a hook that blocks it, for example).
const DROPPED: &str = "Claude Code dropped this message";

pub(super) const STOPPED_TO_READ: &str = "Stopped to read your message";

/// Claude Code ends the step it stopped with a `result` of its own and starts the unread prompts as
/// a new run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepStop {
    No,
    Asked,
    /// The answer `delivering`: nothing stopped yet, but it "may still stop the turn later". Never
    /// recorded: from the protocol text inside Claude Code 2.1.356.
    MayStop,
    Stopped,
    Resuming,
}

#[derive(Debug)]
pub(super) struct Unread {
    pub uuid: String,
    pub prompt_id: String,
    pub after_turn: bool,
    pub stopped: bool,
}

impl ClaudeLive {
    pub(super) fn take_lifecycle(&mut self, message: &Value) {
        self.tells_reads = true;
        let field = |key: &str| message.get(key).and_then(Value::as_str);
        let Some(uuid) = field("command_uuid") else {
            return;
        };
        match field("state") {
            Some("started") => self.prompt_read(uuid),
            // `completed` is only of an unread prompt when it never `started`.
            Some("cancelled" | "discarded" | "completed") => self.prompt_given_up(uuid),
            _ => {}
        }
    }

    pub(super) fn take_replay(&mut self, message: &Value) {
        if message.get("isReplay").and_then(Value::as_bool) != Some(true) {
            return;
        }
        self.tells_reads = true;
        if let Some(uuid) = message.get("uuid").and_then(Value::as_str) {
            self.prompt_read(uuid);
        }
    }

    /// With no turn running the prompt opened one, and the `init` that comes after starts no other.
    fn prompt_read(&mut self, uuid: &str) {
        let Some(prompt) = self.take_unread(uuid) else {
            return;
        };
        if self.step_stop == StepStop::Resuming {
            self.step_stop = StepStop::No;
        }
        let mid_turn = self.in_turn;
        if !self.in_turn {
            self.in_turn = true;
            // It was started before Claude Code saw the Stop, which so stops this turn.
            self.interrupted = prompt.stopped && self.stop_pending();
            self.queue.push_back(SessionEvent::TurnStarted {});
        }
        self.queue.push_back(SessionEvent::PromptTaken {
            prompt_id: prompt.prompt_id,
            mid_turn,
        });
    }

    fn prompt_given_up(&mut self, uuid: &str) {
        if let Some(prompt) = self.take_unread(uuid) {
            self.queue.push_back(SessionEvent::PromptDropped {
                prompt_id: prompt.prompt_id,
                reason: (!prompt.stopped).then(|| DROPPED.to_string()),
            });
            self.end_if_nothing_left();
        }
    }

    pub(super) fn stop_answered(&mut self, ok: bool, response: &Value) {
        if !ok {
            if !self.stop_pending() {
                for prompt in &mut self.unread {
                    prompt.stopped = false;
                }
            }
            return;
        }
        let cancelled = response
            .get("response")
            .and_then(|data| data.get("cancelled"))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for uuid in cancelled.iter().filter_map(Value::as_str) {
            if let Some(prompt) = self.unread.iter_mut().find(|p| p.uuid == uuid) {
                prompt.stopped = true;
            }
            self.prompt_given_up(uuid);
        }
    }

    fn stop_pending(&self) -> bool {
        self.pending
            .values()
            .any(|p| matches!(p, Pending::Interrupt(_)))
    }

    fn end_if_nothing_left(&mut self) {
        if self.step_stop != StepStop::Resuming || !self.unread.is_empty() {
            return;
        }
        self.step_stop = StepStop::No;
        self.interrupted = false;
        self.in_turn = false;
        self.queue
            .push_back(SessionEvent::TurnEnded(TurnEnd::Interrupted));
    }

    pub(super) fn step_stop_answered(&mut self, response: &Value) {
        let data = response.get("response").unwrap_or(&Value::Null);
        let answer = data.get("send_now").and_then(Value::as_str);
        let stopped = answer == Some("stopped")
            && data
                .get("still_queued")
                .and_then(Value::as_array)
                .is_some_and(|queued| !queued.is_empty());
        if stopped {
            self.step_stop = StepStop::Stopped;
        } else if self.step_stop == StepStop::Asked {
            let may_stop = answer == Some("delivering") && self.in_turn && !self.unread.is_empty();
            self.step_stop = if may_stop {
                StepStop::MayStop
            } else {
                StepStop::No
            };
        }
    }

    pub(super) fn goes_on_after(&mut self, result: &Value) -> bool {
        let step_stopped = match self.step_stop {
            StepStop::Stopped => true,
            StepStop::MayStop => result
                .get("terminal_reason")
                .and_then(Value::as_str)
                .is_some_and(|reason| reason.starts_with("aborted_")),
            StepStop::No | StepStop::Asked | StepStop::Resuming => false,
        };
        let goes_on = step_stopped && !self.interrupted && !self.unread.is_empty();
        self.step_stop = if goes_on {
            StepStop::Resuming
        } else {
            StepStop::No
        };
        goes_on
    }

    fn take_unread(&mut self, uuid: &str) -> Option<Unread> {
        let at = self.unread.iter().position(|p| p.uuid == uuid)?;
        let prompt = self.unread.remove(at);
        if self.unread.is_empty() && self.step_stop == StepStop::MayStop {
            self.step_stop = StepStop::No;
        }
        prompt
    }

    /// A Claude Code too old to tell what it reads would leave the prompts unread for good.
    pub(super) fn assume_read(&mut self) {
        if self.tells_reads {
            return;
        }
        for (i, prompt) in std::mem::take(&mut self.unread).into_iter().enumerate() {
            self.queue.push_back(SessionEvent::PromptTaken {
                prompt_id: prompt.prompt_id,
                mid_turn: i > 0 || !prompt.after_turn,
            });
        }
    }
}
