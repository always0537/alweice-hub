//! What a live session asks of the person and how it is answered: the requests an agent makes
//! (a permission, a question, a plan to approve), the answers to them, and the other values the
//! events of a live session carry.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One model or mode the agent offers. JSON: `{"id":"default","name":"Default (recommended)"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

/// How a request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestOutcome {
    Answered,
    Cancelled,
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

/// One answer a request offers. Every option stands for an answer the agent or its protocol
/// gives; the label is the adapter's text for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestOption {
    pub id: String,
    pub label: String,
}

/// One question of a [`RequestKind::Question`] request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub options: Vec<RequestOption>,
    /// Whether more than one option may be picked.
    pub multi: bool,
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
/// options picked).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    Option {
        #[serde(rename = "optionId")]
        option_id: String,
    },
    Answers {
        answers: BTreeMap<String, Vec<String>>,
    },
}
