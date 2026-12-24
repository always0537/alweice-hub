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
//! [`LiveSession::add_prompt`]: crate::session::LiveSession::add_prompt

use serde_json::Value;

use super::ClaudeLive;
use crate::session::SessionEvent;

/// Why a prompt will not be read, when Claude Code gave it up without saying why (a hook that
/// blocks it, for example).
const DROPPED: &str = "Claude Code dropped this message";

/// A prompt the agent has not read yet.
#[derive(Debug)]
pub(super) struct Unread {
    /// The `uuid` of its line, which Claude Code names it by.
    pub uuid: String,
    /// The caller's id for it.
    pub prompt_id: String,
    /// It was given when no turn ran any more, so reading it starts one.
    pub after_turn: bool,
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
        let mid_turn = self.in_turn;
        if !self.in_turn {
            self.in_turn = true;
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
                reason: Some(DROPPED.to_string()),
            });
        }
    }

    fn take_unread(&mut self, uuid: &str) -> Option<Unread> {
        let at = self.unread.iter().position(|p| p.uuid == uuid)?;
        self.unread.remove(at)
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
