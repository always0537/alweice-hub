//! What a live session asks of the person and how it is answered: the requests an agent makes
//! (a permission, a question, a plan to approve), the answers to them, and the other values the
//! events of a live session carry.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

/// One model, mode or effort the agent offers. JSON: `{"id":"default","name":"Default (recommended)"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

impl Choice {
    /// The effort `id` of an agent that gives efforts no names of their own.
    pub fn effort(id: &str) -> Choice {
        let name = match id {
            "xhigh" => "Extra high".to_string(),
            _ => {
                let mut rest = id.chars();
                rest.next()
                    .map(|first| first.to_uppercase().chain(rest).collect())
                    .unwrap_or_default()
            }
        };
        Choice {
            id: id.to_string(),
            name,
        }
    }
}

/// How a request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestOutcome {
    Answered,
    Cancelled,
}

/// Who answered a request. JSON: `"user"`, `"lead"` (of the team the session is in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnsweredBy {
    User,
    Lead,
}

/// Why a turn ended. JSON: `{"reason":"done"}`, `{"reason":"error","message":"..."}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum TurnEnd {
    Done,
    Interrupted,
    Error { message: String },
}

/// What kind of answer a request waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    /// May the agent do something (run a command, edit a file)?
    Permission,
    /// Questions with options to pick from; [`Request::questions`] holds them.
    Question,
    /// May the agent go on with this plan? [`Request::body`] holds it.
    Plan,
}

/// How long what an option allows holds. JSON: `"once"`, `"always"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionRole {
    /// Only what is asked now.
    Once,
    /// The like of it later too, if only in this session.
    Always,
}

/// One answer a request offers. Every option stands for an answer the agent or its protocol
/// gives; the label is the adapter's text for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestOption {
    pub id: String,
    pub label: String,
    /// `None` for one that allows nothing, an option of a question, and one the adapter does not
    /// know: a lead may only pick [`OptionRole::Once`], so a guess would let it allow too much.
    /// Left out of the JSON when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<OptionRole>,
}

/// One question of a [`RequestKind::Question`] request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub options: Vec<RequestOption>,
    /// Whether more than one option may be picked.
    pub multi: bool,
    /// Whether it takes an answer in the person's own words; left out of the JSON when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

/// The agent waits for an answer. JSON:
/// `{"requestId":"q1","kind":"permission","title":"Run cargo test","body":null,"options":[{"id":"allow","label":"Allow once"}]}`;
/// a question request also has `"questions":[...]` and its `options` are `[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub request_id: String,
    pub kind: RequestKind,
    pub title: String,
    /// The plan's text for a plan request; written as `null` when there is none.
    pub body: Option<String>,
    /// The answers of a permission or plan request; empty for a question request.
    pub options: Vec<RequestOption>,
    /// The questions of a question request; left out of the JSON when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
}

/// An answer to a [`Request`]. JSON: `{"optionId":"allow"}` for a permission or plan request,
/// `{"answers":{"0":["0","1"]}}` for a question request (the question's id, then the ids of the
/// options picked), with `"own":{"0":"Purple"}` for the questions answered in the person's own
/// words, as typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    Option {
        #[serde(rename = "optionId")]
        option_id: String,
    },
    Answers {
        answers: BTreeMap<String, Vec<String>>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        own: BTreeMap<String, String>,
    },
}

/// The label of a request closed by [`LiveSession::refuse`](super::LiveSession::refuse).
pub const REPLIED: &str = "Replied";

/// An answer that does not fit its request. It carries no text: what people see is written by
/// the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadAnswer;

impl Request {
    /// Whether `answer` fits this request (K21), the one place answers are checked:
    /// - a permission or plan request takes an [`Answer::Option`] whose id is one of `options`;
    /// - a question request takes [`Answer::Answers`] answering every question and nothing
    ///   else, each with at least one answer, no option twice, only one answer for a question
    ///   that is not `multi`, and only ids among that question's options. The person's own words
    ///   are an answer too, not blank and only for a question with `own`.
    pub fn check(&self, answer: &Answer) -> Result<(), BadAnswer> {
        match (self.kind, answer) {
            (RequestKind::Permission | RequestKind::Plan, Answer::Option { option_id }) => {
                if self.options.iter().any(|option| option.id == *option_id) {
                    Ok(())
                } else {
                    Err(BadAnswer)
                }
            }
            (RequestKind::Question, Answer::Answers { answers, own }) => {
                let asked = |id: &String| self.questions.iter().any(|q| q.id == *id);
                if !answers.keys().chain(own.keys()).all(asked) {
                    return Err(BadAnswer);
                }
                for question in &self.questions {
                    let picked = answers.get(&question.id).map_or(&[][..], Vec::as_slice);
                    let typed = own.get(&question.id);
                    if typed.is_some_and(|text| !question.own || text.trim().is_empty()) {
                        return Err(BadAnswer);
                    }
                    let count = picked.len() + usize::from(typed.is_some());
                    if count == 0 || (!question.multi && count > 1) {
                        return Err(BadAnswer);
                    }
                    let mut seen = HashSet::new();
                    for id in picked {
                        let offered = question.options.iter().any(|option| option.id == *id);
                        if !offered || !seen.insert(id) {
                            return Err(BadAnswer);
                        }
                    }
                }
                Ok(())
            }
            _ => Err(BadAnswer),
        }
    }
}
