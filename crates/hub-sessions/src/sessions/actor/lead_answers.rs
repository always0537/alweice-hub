use std::collections::BTreeMap;

use hub_agent_base::session::{
    Answer, AnsweredBy, Mail, OptionRole, Request, RequestOutcome, SessionEvent, WordsFrom,
};

use super::{Actor, Asker, Message};
use crate::sessions::SessionError;

pub enum LeadAnswer {
    Allow,
    Answers(BTreeMap<String, Vec<String>>),
    Refuse(Option<Box<Mail>>),
}

#[derive(Debug, Clone, Copy)]
pub(super) enum LeadSaid {
    Allowed,
    Answered,
    Denied,
}

impl LeadSaid {
    fn label(self, given: Option<String>) -> String {
        match self {
            LeadSaid::Allowed => "Lead allowed".to_string(),
            LeadSaid::Answered => format!("Lead answered: {}", given.unwrap_or_default()),
            LeadSaid::Denied => "Lead denied".to_string(),
        }
    }
}

fn allow_once(request: &Request) -> Result<Answer, SessionError> {
    let mut options = request.options.iter();
    let once = options.find(|option| option.role == Some(OptionRole::Once));
    let option_id = once.ok_or(SessionError::BadAnswer)?.id.clone();
    Ok(Answer::Option { option_id })
}

impl Actor {
    pub(super) async fn lead_answers(
        &mut self,
        request_id: &str,
        given: LeadAnswer,
    ) -> Result<(), SessionError> {
        let index = self.open_of_worker(request_id)?;
        if let Asker::Hub(_) = self.open[index].asker {
            return Err(SessionError::UserOnly);
        }
        let request = self.open[index].request.clone();
        let (said, sent) = match given {
            LeadAnswer::Allow => {
                let answer = allow_once(&request)?;
                let sent = self.answer_agent(&request, answer).await;
                (LeadSaid::Allowed, sent)
            }
            LeadAnswer::Answers(answers) => {
                let own = BTreeMap::new();
                let answer = Answer::Answers { answers, own };
                let sent = self.answer_agent(&request, answer).await;
                (LeadSaid::Answered, sent)
            }
            LeadAnswer::Refuse(reason) => {
                let sent = self.refuse_with(&request, reason).await;
                (LeadSaid::Denied, sent)
            }
        };
        sent?;
        let open = &mut self.open[index];
        open.asker = Asker::Agent { answered: true };
        open.lead_said = Some(said);
        Ok(())
    }

    async fn answer_agent(
        &mut self,
        request: &Request,
        answer: Answer,
    ) -> Result<(), SessionError> {
        request
            .check(&answer)
            .map_err(|_| SessionError::BadAnswer)?;
        let sent = self.live.answer(&request.request_id, answer).await;
        sent.map_err(|e| self.command_error(e))
    }

    async fn refuse_with(
        &mut self,
        request: &Request,
        reason: Option<Box<Mail>>,
    ) -> Result<(), SessionError> {
        let words = reason.as_ref().map(|mail| mail.text.clone());
        if let Some(reason) = reason {
            self.prompt(Message::mail(*reason)).await?;
            self.sessions.live().user_or_session_wrote(&self.id);
        }
        let words = words.unwrap_or_default();
        let refused = self
            .live
            .refuse(&request.request_id, &words, WordsFrom::Lead);
        refused.await.map_err(|e| self.command_error(e))
    }

    pub(super) fn with_what_the_lead_said(&self, event: SessionEvent) -> SessionEvent {
        let SessionEvent::RequestClosed {
            request_id,
            outcome: RequestOutcome::Answered,
            label,
            by,
        } = event
        else {
            return event;
        };
        let mut open = self.open.iter();
        let closed = open.find(|open| open.request.request_id == request_id);
        let (label, by) = match closed.and_then(|open| open.lead_said) {
            Some(said) => (Some(said.label(label)), Some(AnsweredBy::Lead)),
            None => (label, by),
        };
        SessionEvent::RequestClosed {
            request_id,
            outcome: RequestOutcome::Answered,
            label,
            by,
        }
    }
}

#[cfg(test)]
mod tests;
