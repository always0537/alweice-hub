//! Codex's requests to the person (approvals, questions, MCP forms) as Hub requests, the Hub's
//! answers as the results Codex waits for, and what to send back when the turn is stopped.

// The running conversation answers Codex's requests through these; until it does, only tests
// call them.
#![cfg_attr(not(test), allow(dead_code))]

use serde_json::{Value, json};

use crate::session::{Answer, Question, Request, RequestKind, RequestOption};

const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE_CHANGE: &str = "item/fileChange/requestApproval";
const PERMISSIONS: &str = "item/permissions/requestApproval";
const EXEC_LEGACY: &str = "execCommandApproval";
const PATCH_LEGACY: &str = "applyPatchApproval";
const ELICITATION: &str = "mcpServer/elicitation/request";
const USER_INPUT: &str = "item/tool/requestUserInput";

/// The requests this knows.
#[derive(Clone, Copy)]
enum Kind {
    Command,
    FileChange,
    Permissions,
    ExecLegacy,
    PatchLegacy,
    Elicitation,
    UserInput,
}

impl Kind {
    fn of(method: &str) -> Option<Kind> {
        Some(match method {
            COMMAND => Kind::Command,
            FILE_CHANGE => Kind::FileChange,
            PERMISSIONS => Kind::Permissions,
            EXEC_LEGACY => Kind::ExecLegacy,
            PATCH_LEGACY => Kind::PatchLegacy,
            ELICITATION => Kind::Elicitation,
            USER_INPUT => Kind::UserInput,
            _ => return None,
        })
    }
}

/// The protocol's whole set of decisions for a command or file change, for a request that
/// does not list its own.
const ALL_DECISIONS: &[&str] = &["accept", "acceptForSession", "decline", "cancel"];

/// The legacy approvals' decisions. The legacy protocol has no `cancel`: `abort` denies and
/// ends the turn.
const LEGACY_DECISIONS: &[(&str, &str)] = &[
    ("approved", "Allow once"),
    ("approved_for_session", "Allow for this session"),
    ("abort", "Deny and stop"),
];

const GRANT: &str = "grant";
const DENY: &str = "deny";

const ELICITATION_ACCEPT: &str = "accept";
const ELICITATION_DECLINE: &str = "decline";
const ELICITATION_CANCEL: &str = "cancel";

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn option(id: &str, label: impl Into<String>) -> RequestOption {
    RequestOption {
        id: id.to_string(),
        label: label.into(),
    }
}

fn permission(
    request_id: &str,
    title: String,
    body: Option<String>,
    options: Vec<RequestOption>,
) -> Request {
    Request {
        request_id: request_id.to_string(),
        kind: RequestKind::Permission,
        title,
        body,
        options,
        questions: Vec::new(),
    }
}

/// The decisions a command or file change offers: its `availableDecisions`, or the whole set
/// when it has none.
fn decisions(params: &Value) -> Vec<Value> {
    match params.get("availableDecisions").and_then(Value::as_array) {
        Some(list) => list.clone(),
        None => ALL_DECISIONS.iter().map(|id| json!(id)).collect(),
    }
}

/// A decision's id: the string itself, or the only key of an object such as
/// `{"acceptWithExecpolicyAmendment":{...}}`.
fn decision_id(decision: &Value) -> Option<&str> {
    match decision {
        Value::String(id) => Some(id),
        Value::Object(map) if map.len() == 1 => map.keys().next().map(String::as_str),
        _ => None,
    }
}

fn decision_label(id: &str, decision: &Value) -> String {
    match id {
        "accept" => "Allow once".to_string(),
        "acceptForSession" => "Allow for this session".to_string(),
        "acceptWithExecpolicyAmendment" => {
            let amendment = decision
                .pointer("/acceptWithExecpolicyAmendment/execpolicy_amendment")
                .and_then(Value::as_array)
                .map(|words| {
                    words
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            format!("Always allow {amendment}").trim_end().to_string()
        }
        "decline" => "Deny".to_string(),
        // Codex's `cancel` declines and also ends the turn.
        "cancel" => "Deny and stop".to_string(),
        other => other.to_string(),
    }
}

fn decision_options(params: &Value) -> Vec<RequestOption> {
    decisions(params)
        .iter()
        .filter_map(|decision| {
            let id = decision_id(decision)?;
            Some(option(id, decision_label(id, decision)))
        })
        .collect()
}

fn reason(params: &Value) -> Option<String> {
    str_field(params, "reason").map(str::to_string)
}

fn command_title(params: &Value) -> String {
    // `command` is the whole shell line Codex runs (the shell's path included); the first
    // action is what the model asked for.
    let action = params
        .pointer("/commandActions/0/command")
        .and_then(Value::as_str);
    action
        .or_else(|| str_field(params, "command"))
        .unwrap_or_default()
        .to_string()
}

fn edit_title(files: &[impl AsRef<str>]) -> String {
    if files.is_empty() {
        "Edit files".to_string()
    } else {
        let names: Vec<&str> = files.iter().map(AsRef::as_ref).collect();
        format!("Edit {}", names.join(", "))
    }
}

fn has_fields(params: &Value) -> bool {
    params
        .pointer("/requestedSchema/properties")
        .and_then(Value::as_object)
        .is_some_and(|fields| !fields.is_empty())
}

fn questions(params: &Value) -> Vec<Question> {
    let Some(list) = params.get("questions").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter(|question| question.is_object())
        .map(|question| Question {
            id: str_field(question, "id").unwrap_or_default().to_string(),
            text: str_field(question, "question")
                .unwrap_or_default()
                .to_string(),
            // A label is both the option's id and what Codex wants back. Codex's free-text
            // `isOther` answer is not offered: the Hub has no place to type one.
            options: question
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|o| str_field(o, "label"))
                        .map(|label| option(label, label))
                        .collect()
                })
                .unwrap_or_default(),
            multi: false,
        })
        .collect()
}

/// A Codex request as a Hub request; `None` for a method this does not know (the caller
/// answers it with an error). `title_prefix` is `"<agentPath>: "` for a child conversation's
/// request and empty otherwise; `file_changes` are the files of the file change item the
/// request is about, which the request itself does not name.
pub(super) fn to_request(
    request_id: &str,
    method: &str,
    params: &Value,
    title_prefix: &str,
    file_changes: Option<&[String]>,
) -> Option<Request> {
    let request = match Kind::of(method)? {
        Kind::Command => permission(
            request_id,
            format!("{title_prefix}Run {}", command_title(params)),
            reason(params),
            decision_options(params),
        ),
        Kind::FileChange => permission(
            request_id,
            format!(
                "{title_prefix}{}",
                edit_title(file_changes.unwrap_or_default())
            ),
            reason(params),
            decision_options(params),
        ),
        Kind::Permissions => permission(
            request_id,
            format!(
                "{title_prefix}{}",
                str_field(params, "reason").unwrap_or("Grant more permissions")
            ),
            None,
            vec![option(GRANT, "Allow"), option(DENY, "Deny")],
        ),
        Kind::ExecLegacy => {
            let words: Vec<&str> = params
                .get("command")
                .and_then(Value::as_array)
                .map(|words| words.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            permission(
                request_id,
                format!("{title_prefix}Run {}", words.join(" ")),
                reason(params),
                legacy_options(),
            )
        }
        Kind::PatchLegacy => {
            let files: Vec<&str> = params
                .get("fileChanges")
                .and_then(Value::as_object)
                .map(|files| files.keys().map(String::as_str).collect())
                .unwrap_or_default();
            permission(
                request_id,
                format!("{title_prefix}{}", edit_title(&files)),
                reason(params),
                legacy_options(),
            )
        }
        Kind::Elicitation => {
            // The Hub cannot fill in a form, so a request that wants fields may only be
            // declined or cancelled.
            let mut options = Vec::new();
            if !has_fields(params) {
                options.push(option(ELICITATION_ACCEPT, "Allow"));
            }
            options.push(option(ELICITATION_DECLINE, "Deny"));
            options.push(option(ELICITATION_CANCEL, "Cancel"));
            permission(
                request_id,
                format!(
                    "{title_prefix}{}",
                    str_field(params, "message").unwrap_or_default()
                ),
                None,
                options,
            )
        }
        Kind::UserInput => {
            let questions = questions(params);
            let header = params
                .pointer("/questions/0/header")
                .and_then(Value::as_str)
                .unwrap_or("Question");
            Request {
                request_id: request_id.to_string(),
                kind: RequestKind::Question,
                title: format!("{title_prefix}{header}"),
                body: None,
                options: Vec::new(),
                questions,
            }
        }
    };
    Some(request)
}

fn legacy_options() -> Vec<RequestOption> {
    LEGACY_DECISIONS
        .iter()
        .map(|(id, label)| option(id, *label))
        .collect()
}

/// The result to send Codex for `answer`.
#[allow(dead_code)]
pub(super) fn to_result(method: &str, params: &Value, answer: &Answer) -> Value {
    let _ = (method, params, answer);
    Value::Null
}

/// The result to send for this request when the turn is stopped while it waits; `None` when
/// it is not to be answered.
#[allow(dead_code)]
pub(super) fn on_interrupt(method: &str, params: &Value) -> Option<Value> {
    let _ = (method, params);
    None
}

#[cfg(test)]
mod tests;
