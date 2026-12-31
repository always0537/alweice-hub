use std::collections::BTreeMap;

use hub_agent_base::session::{Answer, OptionRole, Request, RequestKind};
use hub_live::tool::ToolOutcome;
use serde::Deserialize;
use serde_json::Value;

use crate::act::{ActError, LeadAnswer};
use crate::open::text_of;
use crate::session::{Ask, Session};
use crate::state::Inner;

#[cfg(test)]
mod tests;

pub(crate) const MAY_BE_DECIDED: &str = "It is not known whether that was done. Do the same again: \
     a request that was answered already stays as it is.";
const ONLY_THE_USER: &str = "Only the user can answer this.";
const NO_REQUEST: &str = "\"request\" must be the requestId of a request of that worker.";
const ONE_OF_BOTH: &str = "Give either \"decision\" or \"answers\", and only one of them.";
const BAD_DECISION: &str = "\"decision\" must be \"allow\" or \"deny\".";
const BAD_ANSWERS: &str = "\"answers\" must hold, for each question by its id, the ids of the \
     options you pick, like {\"0\":[\"1\"]}. If none fits, use \"decision\": \"deny\" with a \
     \"reason\".";
const IS_A_QUESTION: &str = "This is a question: pick options with \"answers\", or use \
     \"decision\": \"deny\" with a \"reason\".";
const NOT_A_QUESTION: &str = "This is not a question: use \"decision\".";
const NOT_ONCE: &str = "This request cannot be allowed for this one time only. Hand it to the \
     user with ask_user, or deny it.";

enum Given {
    Allow,
    Deny(String),
    Answers(BTreeMap<String, Vec<String>>),
}

impl Given {
    fn read(args: &Value) -> Result<Given, String> {
        let (decision, answers) = (&args["decision"], &args["answers"]);
        if decision.is_null() == answers.is_null() {
            return Err(ONE_OF_BOTH.to_string());
        }
        if decision.is_null() {
            let answers = BTreeMap::deserialize(answers);
            return answers.map(Given::Answers).map_err(|_| BAD_ANSWERS.into());
        }
        match decision.as_str() {
            Some("allow") => Ok(Given::Allow),
            Some("deny") => Ok(Given::Deny(text_of(args, "reason")?.unwrap_or_default())),
            _ => Err(BAD_DECISION.to_string()),
        }
    }

    fn check(&self, request: &Request) -> Result<(), &'static str> {
        let is_question = request.kind == RequestKind::Question;
        match self {
            Given::Deny(_) => Ok(()),
            Given::Allow if is_question => Err(IS_A_QUESTION),
            Given::Allow => {
                let mut options = request.options.iter();
                let has_once = options.any(|option| option.role == Some(OptionRole::Once));
                has_once.then_some(()).ok_or(NOT_ONCE)
            }
            Given::Answers(_) if !is_question => Err(NOT_A_QUESTION),
            Given::Answers(answers) => {
                let answer = Answer::Answers {
                    answers: answers.clone(),
                    own: BTreeMap::new(),
                };
                request.check(&answer).map_err(|_| BAD_ANSWERS)
            }
        }
    }

    fn said(&self, request: Option<&Request>) -> String {
        let (said, about) = match self {
            Given::Allow => ("Lead allowed", request.map(|request| request.title.clone())),
            Given::Deny(_) => ("Lead denied", request.map(|request| request.title.clone())),
            Given::Answers(answers) => (
                "Lead answered",
                request.map(|request| labels(request, answers)),
            ),
        };
        about.map_or_else(|| said.to_string(), |about| format!("{said}: {about}"))
    }
}

fn labels(request: &Request, answers: &BTreeMap<String, Vec<String>>) -> String {
    let of_questions = request.questions.iter().map(|question| {
        let picked = answers.get(&question.id).into_iter().flatten();
        let labels = picked.filter_map(|id| {
            let mut options = question.options.iter();
            let option = options.find(|option| option.id == *id)?;
            Some(option.label.as_str())
        });
        labels.collect::<Vec<_>>().join(", ")
    });
    of_questions.collect::<Vec<_>>().join("; ")
}

pub(crate) fn request_id(args: &Value) -> Result<&str, String> {
    let id = args["request"].as_str().filter(|id| !id.is_empty());
    id.ok_or_else(|| NO_REQUEST.to_string())
}

pub(crate) fn ask_of<'a>(worker: &'a Session, request: &str) -> Option<&'a Ask> {
    let mut asks = worker.asks.iter();
    asks.find(|ask| ask.request_id == request)
}

impl Inner {
    pub(crate) async fn answer_worker(&self, by: &str, args: &Value) -> ToolOutcome {
        match self.answer(by, args).await {
            Ok(said) => ToolOutcome::Ok(said),
            Err(why) => ToolOutcome::Err(why),
        }
    }

    async fn answer(&self, by: &str, args: &Value) -> Result<String, String> {
        let pair = self.lead_and_worker(by, args).await?;
        let id = request_id(args)?;
        let given = Given::read(args)?;
        let ask = ask_of(&pair.worker.session, id);
        if ask.is_some_and(|ask| ask.user_only) {
            return Err(ONLY_THE_USER.to_string());
        }
        let request = ask.and_then(|ask| Request::deserialize(&ask.request).ok());
        if ask.is_some_and(|ask| ask.outcome.is_none())
            && let Some(request) = &request
        {
            given.check(request)?;
        }
        let said = given.said(request.as_ref());
        let answer = match given {
            Given::Allow => LeadAnswer::Allow,
            Given::Answers(answers) => LeadAnswer::Answers(answers),
            Given::Deny(reason) => LeadAnswer::Refuse {
                reason,
                from: self.changes.everyone().mail_from(&pair.lead),
            },
        };
        let worker = &pair.worker.place;
        match self.acting.answer(worker, id, answer).await {
            Ok(()) => {
                self.decisions.lead_decided(worker, id);
                Ok(said)
            }
            Err(ActError::Unknown) => Err(MAY_BE_DECIDED.to_string()),
            Err(why) => Err(why.to_string()),
        }
    }
}
