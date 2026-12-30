//! Turning session events into the items of a conversation (DESIGN-04 K3, DESIGN-05 K103).

use std::collections::HashMap;

use super::{
    CompactionState, Item, Mail, RequestKind, SessionEvent, ToolPicture, TurnEnd, split_mail,
    split_notes, split_pictures,
};

/// The items of a conversation, built one event at a time:
/// - `text` is added to the last item when that is the assistant's with the same message id,
///   else starts a new assistant item (so one message split by another item is two items);
/// - `thinking` is added to the last item when that is a thinking item, with `"\n\n"` between
///   when its message id differs from the item's current one (the item then takes the new id);
///   else it starts a new thinking item. Thinking in a row is so always one item, and text and
///   thinking are never joined to each other;
/// - `tool_call` adds a tool item with no result yet, with the call's details;
/// - `tool_result` goes into the latest tool item with its id (none: nothing changes): `ok` and
///   `output` are written as they are, `diff`, `title`, `kind`, `target` and `todos` replace the
///   item's when they are not `null` (a to-do change only the result knows, such as an id,
///   wins over the call's), the item is `truncated` when either was, and a result's `picture`
///   gives the item's picture its `id` (only when the item has a picture, from its call: a result
///   never makes one);
/// - `request` adds nothing yet; its `request_closed` adds a request item with the answer's
///   label (`None` when cancelled) and who gave it. A `request_closed` for a request never seen
///   adds nothing;
/// - `compact_started` adds a compaction item with its trigger, `pending`;
/// - `compact_ended` marks the last `pending` compaction item: succeeded (no state) when `ok`,
///   else `failed`. With none `pending`, nothing changes;
/// - `turn_ended` first marks every compaction item still `pending` as `failed` (in case the
///   adapter missed its `compact_ended`), then adds a notice when the turn was interrupted
///   (`Interrupted.`) or failed (`This turn failed: <message>`), nothing when it was done;
/// - the other events (`ready`, `history`, `turn_started`, `model_changed`, `mode_changed`,
///   `effort_changed`, `usage`, `quota`, `background`, `reply_arrived`, `title`, `prompt_taken`,
///   `prompt_dropped`, `prompt_deferred`, `exited`) add nothing;
/// - [`Folder::push_user`], [`Folder::push_mid_turn_user`] and [`Folder::push_prompt`] add a user
///   item.
#[derive(Debug, Clone, Default)]
pub struct Folder {
    items: Vec<Item>,
    /// The kind and title of each request not closed yet, by request id.
    open_requests: HashMap<String, (RequestKind, String)>,
}

impl Folder {
    pub fn new() -> Folder {
        Folder::default()
    }

    pub fn push_event(&mut self, event: &SessionEvent) {
        match event {
            SessionEvent::Text { message_id, delta } => {
                if let Some(Item::Assistant {
                    text,
                    message_id: Some(last),
                }) = self.items.last_mut()
                    && last == message_id
                {
                    text.push_str(delta);
                } else {
                    self.items.push(Item::Assistant {
                        text: delta.clone(),
                        message_id: Some(message_id.clone()),
                    });
                }
            }
            SessionEvent::Thinking { message_id, delta } => {
                if let Some(Item::Thinking {
                    text,
                    message_id: last,
                }) = self.items.last_mut()
                {
                    if last.as_deref() != Some(message_id.as_str()) {
                        text.push_str("\n\n");
                        *last = Some(message_id.clone());
                    }
                    text.push_str(delta);
                } else {
                    self.items.push(Item::Thinking {
                        text: delta.clone(),
                        message_id: Some(message_id.clone()),
                    });
                }
            }
            SessionEvent::ToolCall {
                tool_call_id,
                title,
                kind,
                target,
                input,
                diff,
                todos,
                picture,
                truncated,
            } => self.items.push(Item::Tool {
                title: title.clone(),
                ok: None,
                tool_call_id: Some(tool_call_id.clone()),
                kind: *kind,
                target: target.clone(),
                input: input.clone(),
                output: None,
                diff: diff.clone(),
                todos: todos.clone(),
                picture: picture.as_ref().map(|picture| {
                    Box::new(ToolPicture {
                        id: None,
                        path: picture.path.clone(),
                        title: picture.title.clone(),
                    })
                }),
                truncated: *truncated,
            }),
            SessionEvent::ToolResult {
                tool_call_id,
                ok,
                output,
                diff,
                title,
                kind,
                target,
                todos,
                picture,
                truncated,
            } => {
                let tool = self.items.iter_mut().rev().find(|item| {
                    matches!(item, Item::Tool { tool_call_id: Some(id), .. } if id == tool_call_id)
                });
                if let Some(Item::Tool {
                    title: tool_title,
                    ok: tool_ok,
                    kind: tool_kind,
                    target: tool_target,
                    output: tool_output,
                    diff: tool_diff,
                    todos: tool_todos,
                    picture: tool_picture,
                    truncated: tool_truncated,
                    ..
                }) = tool
                {
                    *tool_ok = Some(*ok);
                    tool_output.clone_from(output);
                    if let Some(diff) = diff {
                        *tool_diff = Some(diff.clone());
                    }
                    if let Some(title) = title {
                        tool_title.clone_from(title);
                    }
                    if let Some(kind) = kind {
                        *tool_kind = Some(*kind);
                    }
                    if let Some(target) = target {
                        *tool_target = Some(target.clone());
                    }
                    if let Some(todos) = todos {
                        *tool_todos = Some(todos.clone());
                    }
                    if let (Some(shown), Some(tool_picture)) = (picture, tool_picture) {
                        tool_picture.id = Some(shown.id.clone());
                    }
                    *tool_truncated |= *truncated;
                }
            }
            SessionEvent::Request(request) => {
                self.open_requests.insert(
                    request.request_id.clone(),
                    (request.kind, request.title.clone()),
                );
            }
            SessionEvent::RequestClosed {
                request_id,
                label,
                by,
                ..
            } => {
                if let Some((kind, title)) = self.open_requests.remove(request_id) {
                    self.items.push(Item::Request {
                        kind,
                        title,
                        label: label.clone(),
                        by: *by,
                    });
                }
            }
            SessionEvent::CompactStarted { trigger } => self.items.push(Item::Compaction {
                trigger: *trigger,
                state: Some(CompactionState::Pending),
            }),
            SessionEvent::CompactEnded { ok } => {
                let pending = self.items.iter_mut().rev().find_map(|item| match item {
                    Item::Compaction { state, .. } if *state == Some(CompactionState::Pending) => {
                        Some(state)
                    }
                    _ => None,
                });
                if let Some(state) = pending {
                    *state = if *ok {
                        None
                    } else {
                        Some(CompactionState::Failed)
                    };
                }
            }
            SessionEvent::TurnEnded(end) => {
                for item in &mut self.items {
                    if let Item::Compaction { state, .. } = item
                        && *state == Some(CompactionState::Pending)
                    {
                        *state = Some(CompactionState::Failed);
                    }
                }
                let text = match end {
                    TurnEnd::Done => return,
                    TurnEnd::Interrupted => "Interrupted.".to_string(),
                    TurnEnd::Error { message } => format!("This turn failed: {message}"),
                };
                self.items.push(Item::Notice { text });
            }
            SessionEvent::Ready { .. }
            | SessionEvent::History { .. }
            | SessionEvent::TurnStarted {}
            | SessionEvent::ModelChanged { .. }
            | SessionEvent::ModeChanged { .. }
            | SessionEvent::EffortChanged { .. }
            | SessionEvent::Usage { .. }
            | SessionEvent::Quota { .. }
            | SessionEvent::Background { .. }
            | SessionEvent::ReplyArrived {}
            | SessionEvent::Title { .. }
            | SessionEvent::PromptTaken { .. }
            | SessionEvent::PromptDropped { .. }
            | SessionEvent::PromptDeferred { .. }
            | SessionEvent::Exited { .. } => {}
        }
    }

    /// Adds one user item for each call, never joined to the one before: joining the pieces of
    /// one message is the caller's job. `text` is as the agent got it: the lines of its pictures
    /// become the item's `pictures` ([`split_pictures`]), a mail ([`split_mail`]) its `mail`, and
    /// the mails before it ([`split_notes`]) its `notes`; a mail has no pictures, whatever its last
    /// lines look like. `sent` is `false` for a prompt that never reached the agent.
    pub fn push_user(&mut self, text: &str, sent: bool) {
        self.push_text(text, sent, false);
    }

    /// As [`push_user`](Self::push_user), for a prompt the agent read while a turn ran.
    pub fn push_mid_turn_user(&mut self, text: &str) {
        self.push_text(text, true, true);
    }

    fn push_text(&mut self, text: &str, sent: bool, mid_turn: bool) {
        let (notes, text) = split_notes(text).unwrap_or((Vec::new(), text));
        if let Some(mail) = split_mail(text) {
            let text = mail.text.clone();
            self.push_prompt(&text, Vec::new(), Some(mail), notes, sent, mid_turn);
        } else {
            let (typed, pictures) = split_pictures(text);
            self.push_prompt(typed, pictures, None, notes, sent, mid_turn);
        }
    }

    /// As [`push_user`](Self::push_user), for a prompt whose text as `typed` and pictures (their
    /// ids), or the mail it is, and the mails before it are known.
    pub fn push_prompt(
        &mut self,
        typed: &str,
        pictures: Vec<String>,
        mail: Option<Mail>,
        notes: Vec<Mail>,
        sent: bool,
        mid_turn: bool,
    ) {
        self.items.push(Item::User {
            text: typed.to_string(),
            sent,
            mid_turn,
            pictures,
            mail,
            notes,
        });
    }

    pub fn items(&self) -> Vec<Item> {
        self.items.clone()
    }
}

/// `events` folded at once: the same as pushing them one by one into a new [`Folder`].
pub fn fold(events: &[SessionEvent]) -> Vec<Item> {
    let mut folder = Folder::new();
    for event in events {
        folder.push_event(event);
    }
    folder.items
}
