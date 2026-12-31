use hub_agent_base::session::{Mail, TurnEnd};

use super::{Actor, Message, Queued};
use crate::sessions::SessionError;
use crate::sessions::team_mail::{KeptWhy, MailEnd, MailState, is_request};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfTeam {
    pub(super) id: String,
    pub(super) again: bool,
}

pub(super) struct Letter {
    of_team: OfTeam,
    mail: Mail,
}

pub(super) struct Carried {
    own: Option<Letter>,
    notes: Vec<String>,
}

impl Carried {
    pub(super) fn by(queued: &Queued) -> Carried {
        let own = queued.of_team.clone().zip(queued.mail.clone());
        Carried {
            own: own.map(|(of_team, mail)| Letter { of_team, mail }),
            notes: queued.note_ids.clone(),
        }
    }
}

fn ids_in(queued: &Queued) -> impl Iterator<Item = &String> {
    let own = queued.of_team.iter().map(|of_team| &of_team.id);
    queued.note_ids.iter().chain(own)
}

impl Actor {
    fn follow(&self, id: &str, state: MailState, with_agent: bool) {
        self.sessions.follow_mail(&self.id, id, state, with_agent);
    }

    pub(super) fn mail_waits(&self, queued: &Queued) {
        for id in ids_in(queued) {
            self.follow(id, MailState::Waiting, true);
        }
    }

    pub(super) async fn mail_read(&mut self, queued: &Queued) {
        if queued.command.is_some() {
            return;
        }
        let mut read = std::mem::take(&mut self.left_with_agent);
        read.extend(ids_in(queued).cloned());
        if read.is_empty() {
            return;
        }
        for id in &read {
            self.follow(id, MailState::Read, false);
        }
        self.reading.extend(read.iter().cloned());
        self.sessions.delete_mail(&self.id, read).await;
    }

    pub(super) fn mail_turn_over(&mut self, end: MailEnd) {
        for id in std::mem::take(&mut self.reading) {
            self.follow(&id, MailState::Over { end }, false);
        }
    }

    pub(super) async fn mail_deferred(&mut self, carried: Carried) {
        let why = match self.sessions.why_ended(&self.agent_id) {
            _ if self.stopping => KeptWhy::Stopped,
            KeptWhy::Quota => KeptWhy::Quota,
            _ => KeptWhy::Later,
        };
        let state = MailState::Kept { why };
        self.keep_notes(&carried.notes, why, true);
        if let Some(Letter { of_team, mail }) = carried.own {
            self.follow(&of_team.id, state, true);
            self.forget_request(&of_team.id, &mail).await;
        }
    }

    pub(super) async fn mail_dropped(&mut self, carried: Carried, by_agent: bool) {
        if !by_agent {
            self.keep_carried(carried, KeptWhy::Stopped).await;
            return;
        }
        self.keep_notes(&carried.notes, KeptWhy::Later, false);
        let Some(letter) = carried.own else {
            return;
        };
        if letter.of_team.again {
            self.give_up(letter).await;
        } else {
            self.to_give_again.push(letter);
            if !self.turn_running {
                self.give_again().await;
            }
        }
    }

    pub(super) async fn keep_carried(&mut self, carried: Carried, why: KeptWhy) {
        self.keep_notes(&carried.notes, why, false);
        if let Some(letter) = carried.own {
            self.keep_letter(letter, why).await;
        }
    }

    pub(super) fn keep_notes(&self, notes: &[String], why: KeptWhy, with_agent: bool) {
        for id in notes {
            self.follow(id, MailState::Kept { why }, with_agent);
        }
    }

    async fn keep_letter(&mut self, letter: Letter, why: KeptWhy) {
        let Letter { of_team, mail } = letter;
        self.sessions
            .keep_mail(&self.id, &of_team.id, is_request(&mail), why)
            .await;
    }

    async fn give_up(&mut self, letter: Letter) {
        let Letter { of_team, mail } = letter;
        self.follow(&of_team.id, MailState::Dropped, false);
        self.forget_request(&of_team.id, &mail).await;
    }

    async fn forget_request(&mut self, id: &str, mail: &Mail) {
        if is_request(mail) {
            let ids = vec![id.to_string()];
            self.sessions.delete_mail(&self.id, ids).await;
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
        for letter in std::mem::take(&mut self.to_give_again) {
            self.keep_letter(letter, why).await;
        }
    }

    async fn give_again(&mut self) {
        for Letter { mut of_team, mail } in std::mem::take(&mut self.to_give_again) {
            of_team.again = true;
            let message = Message {
                of_team: Some(of_team.clone()),
                ..Message::mail(mail.clone())
            };
            match self.hand_over(message).await {
                Ok(_) => {}
                Err(SessionError::SessionEnded | SessionError::ShuttingDown) => {
                    let why = self.sessions.why_ended(&self.agent_id);
                    self.keep_letter(Letter { of_team, mail }, why).await;
                }
                Err(_) => self.give_up(Letter { of_team, mail }).await,
            }
        }
    }
}
