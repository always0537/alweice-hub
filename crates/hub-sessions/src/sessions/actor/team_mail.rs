use hub_agent_base::session::{Mail, TurnEnd};

use super::{Actor, Message, Queued};
use crate::sessions::SessionError;
use crate::sessions::team_mail::{KeptWhy, MailEnd, MailState, is_request};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfTeam {
    pub(super) id: String,
    pub(super) again: bool,
}

pub(super) struct Unread {
    of_team: OfTeam,
    mail: Mail,
}

impl Unread {
    pub(super) fn of(queued: &Queued) -> Option<Unread> {
        Some(Unread {
            of_team: queued.of_team.clone()?,
            mail: queued.mail.clone()?,
        })
    }
}

impl Actor {
    pub(super) fn mail_waits(&self, queued: &Queued) {
        if let Some(of_team) = &queued.of_team {
            self.sessions
                .follow_mail(&self.id, &of_team.id, MailState::Waiting, true);
        }
    }

    pub(super) async fn mail_read(&mut self, queued: &Queued) {
        if queued.command.is_some() {
            return;
        }
        let mut read = std::mem::take(&mut self.left_with_agent);
        read.extend(queued.of_team.iter().map(|of_team| of_team.id.clone()));
        if read.is_empty() {
            return;
        }
        for id in &read {
            self.sessions
                .follow_mail(&self.id, id, MailState::Read, false);
        }
        self.reading.extend(read.iter().cloned());
        self.sessions.delete_mail(&self.id, read).await;
    }

    pub(super) fn mail_turn_over(&mut self, end: MailEnd) {
        for id in std::mem::take(&mut self.reading) {
            self.sessions
                .follow_mail(&self.id, &id, MailState::Over { end }, false);
        }
    }

    pub(super) async fn mail_deferred(&mut self, unread: Option<Unread>) {
        let Some(Unread { of_team, mail }) = unread else {
            return;
        };
        let why = if self.stopping {
            KeptWhy::Stopped
        } else {
            self.sessions.why_ended(&self.agent_id)
        };
        let state = MailState::Kept { why };
        self.sessions
            .follow_mail(&self.id, &of_team.id, state, true);
        if is_request(&mail) {
            self.sessions.delete_mail(&self.id, vec![of_team.id]).await;
        }
    }

    pub(super) async fn mail_dropped(&mut self, unread: Option<Unread>, by_agent: bool) {
        let Some(unread) = unread else {
            return;
        };
        if !by_agent {
            self.keep_unread(unread, KeptWhy::Stopped).await;
        } else if unread.of_team.again {
            self.give_up(unread).await;
        } else {
            self.to_give_again.push(unread);
            if !self.turn_running {
                self.give_again().await;
            }
        }
    }

    pub(super) async fn keep_unread(&mut self, unread: Unread, why: KeptWhy) {
        let Unread { of_team, mail } = unread;
        self.sessions
            .keep_mail(&self.id, &of_team.id, is_request(&mail), why)
            .await;
    }

    async fn give_up(&mut self, unread: Unread) {
        let Unread { of_team, mail } = unread;
        self.sessions
            .follow_mail(&self.id, &of_team.id, MailState::Dropped, false);
        if is_request(&mail) {
            self.sessions.delete_mail(&self.id, vec![of_team.id]).await;
        }
    }

    pub(super) async fn give_again_after(&mut self, end: &TurnEnd) {
        if *end == TurnEnd::Interrupted {
            self.keep_all_to_give_again(KeptWhy::Stopped).await;
        } else {
            self.give_again().await;
        }
    }

    pub(super) async fn keep_all_to_give_again(&mut self, why: KeptWhy) {
        for unread in std::mem::take(&mut self.to_give_again) {
            self.keep_unread(unread, why).await;
        }
    }

    async fn give_again(&mut self) {
        for Unread { mut of_team, mail } in std::mem::take(&mut self.to_give_again) {
            of_team.again = true;
            let message = Message {
                of_team: Some(of_team.clone()),
                ..Message::mail(mail.clone())
            };
            match self.hand_over(message).await {
                Ok(_) => {}
                Err(SessionError::SessionEnded) => {
                    let why = self.sessions.why_ended(&self.agent_id);
                    self.keep_unread(Unread { of_team, mail }, why).await;
                }
                Err(_) => self.give_up(Unread { of_team, mail }).await,
            }
        }
    }
}
