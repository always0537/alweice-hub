use hub_agent_base::session::{AnsweredBy, Request, RequestOutcome};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Actor, Asker, Open};
use crate::sessions::live::Entry;
use crate::sessions::{NoticeKind, SessionError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    Lead,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandedBy {
    Lead,
    Hub,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AskOutcome {
    pub label: Option<String>,
    pub by: Option<AnsweredBy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub request_id: String,
    pub to: WaitsFor,
    pub by: Option<HandedBy>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub user_only: bool,
    pub note: Option<String>,
    pub request: Request,
    pub outcome: Option<AskOutcome>,
}

impl Actor {
    fn ask_of(&self, open: &Open) -> Ask {
        let request = self.shown(&open.request);
        let user_only = matches!(open.asker, Asker::Hub(_));
        Ask {
            request_id: request.request_id.clone(),
            to: if user_only {
                WaitsFor::User
            } else {
                WaitsFor::Lead
            },
            by: user_only.then_some(HandedBy::Hub),
            user_only,
            note: None,
            request,
            outcome: None,
        }
    }

    pub(super) fn set_asks(&mut self, asks: Vec<Ask>) {
        if asks == self.asks {
            return;
        }
        self.asks = asks;
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            handle.asks = self.asks.clone();
        }
        self.publish("session.patch", json!({ "asks": self.asks }));
    }

    pub(super) fn open_new(&mut self, open: Open) {
        if self.is_worker {
            let ask = self.ask_of(&open);
            let mut asks = self.asks.clone();
            asks.retain(|other| other.request_id != ask.request_id);
            let is_users = ask.to == WaitsFor::User;
            asks.push(ask);
            self.set_asks(asks);
            if is_users {
                self.sessions.notify(&self.id, NoticeKind::NeedsYou);
            }
        }
        self.open.push(open);
    }

    pub(super) fn ask_closed(
        &mut self,
        request_id: &str,
        outcome: RequestOutcome,
        label: Option<&str>,
        by: Option<AnsweredBy>,
    ) {
        let shown_id = self.shown_id(request_id);
        let mut asks = self.asks.clone();
        asks.retain_mut(|ask| {
            if ask.request_id != shown_id {
                return true;
            }
            ask.outcome = Some(match outcome {
                RequestOutcome::Answered => AskOutcome {
                    label: label.map(str::to_string),
                    by: by.or(Some(AnsweredBy::User)),
                },
                RequestOutcome::Cancelled => AskOutcome {
                    label: None,
                    by: None,
                },
            });
            ask.by == Some(HandedBy::Lead)
        });
        self.set_asks(asks);
    }

    pub(super) fn joined(&mut self) {
        let asks = self.open.iter().map(|open| self.ask_of(open)).collect();
        self.set_asks(asks);
    }

    pub(super) fn left(&mut self) {
        let now_the_users = self
            .asks
            .iter()
            .any(|ask| ask.to == WaitsFor::Lead && ask.outcome.is_none());
        self.set_asks(Vec::new());
        if now_the_users {
            self.sessions.notify(&self.id, NoticeKind::NeedsYou);
        }
    }

    pub(super) fn open_of_worker(&self, request_id: &str) -> Result<usize, SessionError> {
        if self.is_worker {
            self.open_request(request_id)
        } else {
            Err(SessionError::NotAWorker)
        }
    }

    pub(super) fn hand_to_user(
        &mut self,
        request_id: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), SessionError> {
        self.open_of_worker(request_id)?;
        let mut asks = self.asks.clone();
        let waiting = asks
            .iter_mut()
            .find(|ask| ask.request_id == request_id && ask.to == WaitsFor::Lead);
        let Some(ask) = waiting else {
            return Ok(());
        };
        ask.to = WaitsFor::User;
        ask.by = Some(by);
        ask.note = note;
        self.set_asks(asks);
        if by == HandedBy::Hub {
            self.sessions.notify(&self.id, NoticeKind::NeedsYou);
        }
        Ok(())
    }
}
