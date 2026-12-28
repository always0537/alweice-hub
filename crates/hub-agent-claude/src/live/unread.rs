//! The prompts given to Claude Code while a turn runs ([`LiveSession::add_prompt`]) that it has
//! not read yet, and what it says of them.
//!
//! The SDK (0.2.205) has none of this: it reads `command_lifecycle` only to count the prompts no
//! `result` has answered. The lines and their order are those Claude Code 2.1.356 printed in the
//! PRD-49 recordings (`tests/fixtures/claude/live/dialog_*.jsonl`):
//! - `command_lifecycle` with the prompt's `uuid` as `command_uuid`: `queued` when it came in,
//!   `started` when the agent reads it, then `completed`; `cancelled` or `discarded` when it is
//!   given up;
//! - with `--replay-user-messages` the prompt itself, `isReplay`, when it is read: before its
//!   `started` in the middle of a turn, after it when it opens one.
//!
//! [`LiveSession::add_prompt`]: hub_agent_base::session::LiveSession::add_prompt

use hub_agent_base::session::{SessionEvent, TurnEnd};
use serde_json::Value;

use super::{ClaudeLive, Pending};

/// Why a prompt will not be read, when Claude Code gave it up without saying why (a hook that
/// blocks it, for example).
const DROPPED: &str = "Claude Code dropped this message";

/// The last line of the output of a tool stopped so the agent reads.
pub(super) const STOPPED_TO_READ: &str = "Stopped to read your message";

/// How far a `send_now` that stops the agent's step has come. Claude Code ends what it stopped
/// with a `result` of its own and starts the unread prompts as a new run; for the Hub it is all
/// one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepStop {
    No,
    /// Sent, not answered yet.
    Asked,
    /// Claude Code stopped nothing yet but still may (`delivering`), while a prompt is unread:
    /// the next `result` is the step's only when it says the run was aborted.
    ///
    /// Never recorded: from the protocol text inside Claude Code 2.1.356, which gives this
    /// answer when it first moves work to the background or lets it finish, or is compacting by
    /// itself, and "may still stop the turn later".
    MayStop,
    /// Claude Code stopped the step: the next `result` is the step's, not the turn's.
    Stopped,
    /// That `result` was read: the unread prompts are started next.
    Resuming,
}

/// A prompt the agent has not read yet.
#[derive(Debug)]
pub(super) struct Unread {
    /// The `uuid` of its line, which Claude Code names it by.
    pub uuid: String,
    /// The caller's id for it.
    pub prompt_id: String,
    /// It was given when no turn ran any more, so reading it starts one.
    pub after_turn: bool,
    /// A Stop was sent since: being given up is what the user asked for, not a failure.
    pub stopped: bool,
}

impl ClaudeLive {
    /// A `command_lifecycle` line. One that names no unread prompt is of a prompt sent with
    /// `prompt`, or of one read before.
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

    /// A `user` line that may be a prompt handed back as it is read (`isReplay`).
    pub(super) fn take_replay(&mut self, message: &Value) {
        if message.get("isReplay").and_then(Value::as_bool) != Some(true) {
            return;
        }
        self.tells_reads = true;
        if let Some(uuid) = message.get("uuid").and_then(Value::as_str) {
            self.prompt_read(uuid);
        }
    }

    /// The agent read the prompt `uuid`. With no turn running it opened one, and the `init`
    /// that comes after this starts no other.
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

    /// The agent will not read the prompt `uuid`.
    fn prompt_given_up(&mut self, uuid: &str) {
        if let Some(prompt) = self.take_unread(uuid) {
            self.queue.push_back(SessionEvent::PromptDropped {
                prompt_id: prompt.prompt_id,
                reason: (!prompt.stopped).then(|| DROPPED.to_string()),
            });
            self.end_if_nothing_left();
        }
    }

    /// Claude Code's answer to a Stop (`response` as in the line): the prompts it `cancelled` are
    /// gone, unless their own lines said so before. When it refused, those it was to give up are
    /// still unread.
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

    /// Whether a Stop was sent that Claude Code has not answered yet.
    fn stop_pending(&self) -> bool {
        self.pending
            .values()
            .any(|p| matches!(p, Pending::Interrupt(_)))
    }

    /// The step was stopped for prompts that are all gone now: nothing starts next and no
    /// `result` comes, so the turn ends here.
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

    /// Claude Code's answer to the `interrupt` with `send_now` (`response` as in the line). When
    /// it says it stopped the step and has prompts to go on with, the next `result` does not end
    /// the turn; when it says `delivering`, that is still open ([`StepStop::MayStop`]).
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

    /// A `result` was read: whether the turn goes on after it, with the prompts its step was
    /// stopped for. A Stop pressed since wins, and with none left to read nothing follows.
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
        // Whatever was still open ends with the turn.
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
        // Nothing is left to stop the turn for: an abort from here on is the turn's own.
        if self.unread.is_empty() && self.step_stop == StepStop::MayStop {
            self.step_stop = StepStop::No;
        }
        prompt
    }

    /// At the end of a turn of a Claude Code too old to tell what it reads: the unread prompts
    /// count as read, or they would stay unread for good.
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
