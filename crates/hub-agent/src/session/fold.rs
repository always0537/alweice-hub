//! Turning session events into the items of a conversation (K3).

use super::{Item, SessionEvent};

/// The items of a conversation, built one event at a time:
/// - `text` is added to the last item when that is the assistant's with the same message id,
///   else starts a new assistant item (so one message split by another item is two items);
/// - `tool_call` adds a tool item with no result yet;
/// - `tool_result` sets the result of the latest tool item with its id (none: nothing changes);
/// - [`Folder::push_user`] adds a user item.
#[derive(Debug, Clone, Default)]
pub struct Folder {
    items: Vec<Item>,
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
            SessionEvent::ToolCall {
                tool_call_id,
                title,
            } => self.items.push(Item::Tool {
                title: title.clone(),
                ok: None,
                tool_call_id: Some(tool_call_id.clone()),
            }),
            SessionEvent::ToolResult { tool_call_id, ok } => {
                let tool = self.items.iter_mut().rev().find_map(|item| match item {
                    Item::Tool {
                        ok,
                        tool_call_id: Some(id),
                        ..
                    } if id == tool_call_id => Some(ok),
                    _ => None,
                });
                if let Some(result) = tool {
                    *result = Some(*ok);
                }
            }
            SessionEvent::Ready { .. }
            | SessionEvent::History { .. }
            | SessionEvent::TurnStarted {}
            | SessionEvent::Request(_)
            | SessionEvent::RequestClosed { .. }
            | SessionEvent::TurnEnded(_)
            | SessionEvent::ModelChanged { .. }
            | SessionEvent::ModeChanged { .. }
            | SessionEvent::Title { .. }
            | SessionEvent::Exited { .. } => {}
        }
    }

    /// Adds one user item for each call, never joined to the one before: joining the pieces of
    /// one message is the caller's job.
    pub fn push_user(&mut self, text: &str) {
        self.items.push(Item::User {
            text: text.to_string(),
            sent: true,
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
