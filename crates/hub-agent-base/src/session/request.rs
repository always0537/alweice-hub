use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

impl Choice {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestOutcome {
    Answered,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnsweredBy {
    User,
    Lead,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum TurnEnd {
    Done,
    Interrupted,
    Error { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    Permission,
    Question,
    Plan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionRole {
    Once,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestOption {
    pub id: String,
    pub label: String,
    /// `None` also for an option the adapter does not know: a guess could allow too much.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<OptionRole>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub options: Vec<RequestOption>,
    pub multi: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub request_id: String,
    pub kind: RequestKind,
    pub title: String,
    pub body: Option<String>,
    pub options: Vec<RequestOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
}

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

pub const REPLIED: &str = "Replied";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadAnswer;

impl Request {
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
