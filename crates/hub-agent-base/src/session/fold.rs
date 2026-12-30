use std::collections::HashMap;

use super::{
    CompactionState, Item, Mail, RequestKind, SessionEvent, ToolPicture, TurnEnd, split_mail,
    split_notes, split_pictures,
};

#[derive(Debug, Clone, Default)]
pub struct Folder {
    items: Vec<Item>,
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

    pub fn push_user(&mut self, text: &str, sent: bool) {
        self.push_text(text, sent, false);
    }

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

pub fn fold(events: &[SessionEvent]) -> Vec<Item> {
    let mut folder = Folder::new();
    for event in events {
        folder.push_event(event);
    }
    folder.items
}
