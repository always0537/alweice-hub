use hub_agent_base::session::{
    Answer, OptionRole, Question, Request, RequestKind, RequestOption, WordsFrom,
};
use serde_json::{Value, json};

use crate::tool_title::tool_title;

/// The SDK numbers its callbacks `hook_<n>` from 0 in the order it registers them.
pub(super) const STOP_HOOK: &str = "hook_0";

/// ported from claude-agent-sdk 0.2.193 _internal/query.py Query.initialize (hooks_config)
pub(super) fn hooks() -> Value {
    json!({"Stop": [{"matcher": null, "hookCallbackIds": [STOP_HOOK]}]})
}

pub(super) type AtOnce = Option<Value>;

/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request (the
/// `success_response` it writes)
pub(super) fn success(request_id: &Value, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": response},
    })
}

/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request (the
/// `error_response` it writes)
pub(super) fn error(request_id: &Value, text: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "error", "request_id": request_id, "error": text},
    })
}

pub(super) fn py_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// As Python's `str()` writes it in an f-string, for the JSON values that can occur; a list or an
/// object, which no field read here holds, is written as JSON.
pub(super) fn py_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        other => other.to_string(),
    }
}

/// Python's text for a `KeyError` on `key` (`str(KeyError('x'))` is `'x'`).
pub(super) fn key_error(key: &str) -> String {
    format!("'{key}'")
}

/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request and
/// _handle_sdk_mcp_request (the branches for no registered hook and no SDK MCP server)
///
/// The Stop hook: ported from claude-agent-sdk 0.2.193 _internal/query.py _handle_control_request
/// (hook_callback)
///
/// A request without `request_id`, `request` or `request.subtype` gets no answer: the SDK reads
/// those before its `try`, so the `KeyError` ends its handler without writing anything.
pub(super) fn answer_at_once(message: &Value) -> AtOnce {
    let request_id = message.get("request_id")?;
    let request = message.get("request")?;
    let subtype = request.get("subtype")?;
    let text = match subtype.as_str() {
        Some("hook_callback") => match request.get("callback_id") {
            Some(id) if id.as_str() == Some(STOP_HOOK) => {
                return Some(success(request_id, json!({})));
            }
            Some(id) => format!("No hook callback found for ID: {}", py_str(id)),
            None => key_error("callback_id"),
        },
        Some("mcp_message") => {
            let server_name = request.get("server_name").unwrap_or(&Value::Null);
            let mcp_message = request.get("message").unwrap_or(&Value::Null);
            if !py_truthy(server_name) || !py_truthy(mcp_message) {
                "Missing server_name or message for MCP request".to_string()
            } else if let (Some(name), Some(msg)) = (server_name.as_str(), mcp_message.as_object())
            {
                let id = msg.get("id").cloned().unwrap_or(Value::Null);
                let mcp_response = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("Server '{name}' not found")},
                });
                return Some(success(request_id, json!({"mcp_response": mcp_response})));
            } else {
                // The SDK's `assert isinstance(...)`: an AssertionError, whose text is empty.
                String::new()
            }
        }
        _ => format!("Unsupported control request subtype: {}", py_str(subtype)),
    };
    Some(error(request_id, &text))
}

pub(super) const DENY_MESSAGE: &str = "The user denied this.";
pub(super) const KEEP_PLANNING_MESSAGE: &str = "The user wants to keep planning.";

/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (the
/// `PermissionResultDeny` shape); the text is the Hub's own
pub(super) fn not_answered() -> Value {
    json!({
        "behavior": "deny",
        "message": "The user sent a new message instead of answering.",
    })
}

/// Only the main agent reads prompts, so a subagent gets the words here.
///
/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (the
/// `PermissionResultDeny` shape; `agent_id` is only there for a subagent); the text is the Hub's
/// own
pub(super) fn refused(asked: &Asked, words: &str, from: WordsFrom) -> Value {
    let message = match (from, asked.by_subagent) {
        (WordsFrom::User, false) => return not_answered(),
        (WordsFrom::User, true) => format!("The user did not allow this and replied: {words}"),
        (WordsFrom::Lead, _) if words.is_empty() => denied(asked.kind).to_string(),
        (WordsFrom::Lead, false) => {
            "Your lead, which decides for the user, did not allow this and sent you a message."
                .to_string()
        }
        (WordsFrom::Lead, true) => {
            format!("The lead, which decides for the user, did not allow this and replied: {words}")
        }
    };
    json!({"behavior": "deny", "message": message})
}

fn denied(kind: RequestKind) -> &'static str {
    match kind {
        RequestKind::Plan => KEEP_PLANNING_MESSAGE,
        RequestKind::Permission | RequestKind::Question => DENY_MESSAGE,
    }
}

#[derive(Debug, Clone)]
pub(super) struct Asked {
    pub request_id: Value,
    pub kind: RequestKind,
    pub input: Value,
    pub suggestions: Vec<Value>,
    pub options: Vec<RequestOption>,
    pub by_subagent: bool,
}

pub(super) enum Incoming {
    Answer(Value),
    Ask(Box<(Request, Asked)>),
    Nothing,
}

pub(super) fn incoming(message: &Value) -> Incoming {
    let request = message.get("request");
    let subtype = request
        .and_then(|r| r.get("subtype"))
        .and_then(Value::as_str);
    if subtype != Some("can_use_tool") {
        return match answer_at_once(message) {
            Some(answer) => Incoming::Answer(answer),
            None => Incoming::Nothing,
        };
    }
    let (Some(request_id), Some(request)) = (message.get("request_id"), request) else {
        return Incoming::Nothing;
    };
    match ask(request_id, request) {
        Ok((asked, request)) => Incoming::Ask(Box::new((request, asked))),
        Err(text) => Incoming::Answer(error(request_id, &text)),
    }
}

pub(super) fn id_text(request_id: &Value) -> String {
    py_str(request_id)
}

/// ported from claude-agent-sdk 0.2.190 types.py PermissionUpdate.from_dict (the keys it requires;
/// a `KeyError` there makes `_handle_control_request` answer the whole request with an error)
///
/// Difference, on purpose: a suggestion that is not an object, or `rules` that is not a list, is an
/// error with a text of the Hub's; the SDK's is Python's `AttributeError` or `TypeError` text.
fn check_suggestion(suggestion: &Value) -> Result<(), String> {
    let Some(fields) = suggestion.as_object() else {
        return Err("a permission suggestion is not an object".to_string());
    };
    if !fields.contains_key("type") {
        return Err(key_error("type"));
    }
    match fields.get("rules") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Array(rules)) => {
            for rule in rules {
                if rule.get("toolName").is_none() {
                    return Err(key_error("toolName"));
                }
            }
            Ok(())
        }
        Some(_) => Err("the rules of a permission suggestion are not a list".to_string()),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn suggestion_text(suggestion: &Value) -> String {
    let kind = suggestion.get("type").map(shown).unwrap_or_default();
    let list = |key: &str| -> Vec<&Value> {
        suggestion
            .get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().collect())
            .unwrap_or_default()
    };
    match kind.as_str() {
        "addRules" | "replaceRules" | "removeRules" => list("rules")
            .into_iter()
            .map(|rule| {
                let tool = rule.get("toolName").map(shown).unwrap_or_default();
                match rule.get("ruleContent") {
                    None | Some(Value::Null) => tool,
                    Some(content) => format!("{tool}({})", shown(content)),
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        "setMode" => format!(
            "mode {}",
            suggestion.get("mode").map(shown).unwrap_or_default()
        ),
        "addDirectories" | "removeDirectories" => list("directories")
            .into_iter()
            .map(shown)
            .collect::<Vec<_>>()
            .join(", "),
        _ => kind,
    }
}

fn option(id: &str, label: &str, role: Option<OptionRole>) -> RequestOption {
    RequestOption {
        id: id.to_string(),
        label: label.to_string(),
        role,
    }
}

/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (up to
/// the callback: the order the fields are read in, a missing one answered with its `KeyError` text)
///
/// `AskUserQuestion` takes its answers in `updatedInput`, as Claude Code's documentation says.
fn ask(request_id: &Value, request: &Value) -> Result<(Asked, Request), String> {
    let input = request.get("input").ok_or_else(|| key_error("input"))?;
    let suggestions: Vec<Value> = match request.get("permission_suggestions") {
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    for suggestion in &suggestions {
        check_suggestion(suggestion)?;
    }
    let tool_name = request
        .get("tool_name")
        .ok_or_else(|| key_error("tool_name"))?;
    let tool_name = shown(tool_name);
    let title = tool_title(&tool_name, input);
    let (kind, body, options, questions) = match tool_name.as_str() {
        "AskUserQuestion" => {
            let questions = input
                .get("questions")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .map(|(i, q)| Question {
                    id: i.to_string(),
                    text: q.get("question").map(shown).unwrap_or_default(),
                    options: q
                        .get("options")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .enumerate()
                        .map(|(j, o)| RequestOption {
                            id: j.to_string(),
                            label: o.get("label").map(shown).unwrap_or_default(),
                            role: None,
                        })
                        .collect(),
                    multi: q
                        .get("multiSelect")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    own: true,
                })
                .collect();
            (RequestKind::Question, None, Vec::new(), questions)
        }
        "ExitPlanMode" => (
            RequestKind::Plan,
            input
                .get("plan")
                .and_then(Value::as_str)
                .map(str::to_string),
            vec![
                option("allow", "Approve", Some(OptionRole::Once)),
                option("deny", "Keep planning", None),
            ],
            Vec::new(),
        ),
        _ => {
            let mut options = vec![option("allow", "Allow once", Some(OptionRole::Once))];
            for (i, suggestion) in suggestions.iter().enumerate() {
                options.push(option(
                    &format!("s{i}"),
                    &format!("Always allow {}", suggestion_text(suggestion)),
                    Some(OptionRole::Always),
                ));
            }
            options.push(option("deny", "Deny", None));
            (RequestKind::Permission, None, options, Vec::new())
        }
    };
    let asked = Asked {
        request_id: request_id.clone(),
        kind,
        input: input.clone(),
        suggestions,
        options: options.clone(),
        by_subagent: request.get("agent_id").is_some_and(py_truthy),
    };
    let request = Request {
        request_id: id_text(request_id),
        kind,
        title,
        body,
        options,
        questions,
    };
    Ok((asked, request))
}

/// ported from claude-agent-sdk 0.2.190 types.py PermissionUpdate.from_dict and to_dict, and
/// _internal/query.py _permission_updates_to_wire
fn permission_update_to_wire(suggestion: &Value) -> Option<Value> {
    let field = |key: &str| suggestion.get(key).filter(|v| !v.is_null());
    let kind = suggestion.get("type").cloned().unwrap_or(Value::Null);
    let destination = match suggestion.get("destination") {
        Some(d) if py_truthy(d) => d.clone(),
        _ => Value::String("session".to_string()),
    };
    let mut wire = serde_json::Map::new();
    wire.insert("type".to_string(), kind.clone());
    wire.insert("destination".to_string(), destination);
    match kind.as_str() {
        Some("addRules" | "replaceRules" | "removeRules") => {
            let rules = field("rules")?.as_array()?;
            let behavior = field("behavior")?;
            let rules: Vec<Value> = rules
                .iter()
                .map(|rule| {
                    let mut wire_rule = serde_json::Map::new();
                    let tool = rule.get("toolName").cloned().unwrap_or(Value::Null);
                    wire_rule.insert("toolName".to_string(), tool);
                    if let Some(content) = rule.get("ruleContent").filter(|c| !c.is_null()) {
                        wire_rule.insert("ruleContent".to_string(), content.clone());
                    }
                    Value::Object(wire_rule)
                })
                .collect();
            wire.insert("rules".to_string(), Value::Array(rules));
            wire.insert("behavior".to_string(), behavior.clone());
        }
        Some("setMode") => {
            wire.insert("mode".to_string(), field("mode")?.clone());
        }
        Some("addDirectories" | "removeDirectories") => {
            wire.insert("directories".to_string(), field("directories")?.clone());
        }
        _ => return None,
    }
    Some(Value::Object(wire))
}

/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (the
/// `PermissionResultAllow` and `PermissionResultDeny` shapes)
pub(super) fn answer_response(asked: &Asked, answer: &Answer) -> Result<(Value, String), String> {
    match (asked.kind, answer) {
        (RequestKind::Permission | RequestKind::Plan, Answer::Option { option_id }) => {
            let label = asked
                .options
                .iter()
                .find(|o| o.id == *option_id)
                .map(|o| o.label.clone())
                .ok_or_else(|| format!("no option {option_id}"))?;
            let response = match option_id.as_str() {
                "allow" => json!({"behavior": "allow", "updatedInput": asked.input}),
                "deny" => {
                    json!({"behavior": "deny", "message": denied(asked.kind)})
                }
                id => {
                    let suggestion = id
                        .strip_prefix('s')
                        .and_then(|i| i.parse::<usize>().ok())
                        .and_then(|i| asked.suggestions.get(i))
                        .ok_or_else(|| format!("no option {id}"))?;
                    let mut response = json!({"behavior": "allow", "updatedInput": asked.input});
                    if let Some(update) = permission_update_to_wire(suggestion) {
                        response["updatedPermissions"] = json!([update]);
                    }
                    response
                }
            };
            Ok((response, label))
        }
        (RequestKind::Question, Answer::Answers { answers, own }) => {
            let questions = asked.input.get("questions").cloned().unwrap_or(Value::Null);
            let mut by_text = serde_json::Map::new();
            let mut labels = Vec::new();
            for (i, question) in questions.as_array().into_iter().flatten().enumerate() {
                let options = question.get("options").and_then(Value::as_array);
                let id = i.to_string();
                let mut picked: Vec<String> = answers
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .map(|j| {
                        j.parse::<usize>()
                            .ok()
                            .and_then(|j| options?.get(j))
                            .and_then(|o| o.get("label"))
                            .map(shown)
                            .ok_or_else(|| format!("no option {j} in question {i}"))
                    })
                    .collect::<Result<_, _>>()?;
                picked.extend(own.get(&id).cloned());
                let joined = picked.join(", ");
                let text = question.get("question").map(shown).unwrap_or_default();
                by_text.insert(text, Value::String(joined.clone()));
                labels.push(joined);
            }
            let response = json!({
                "behavior": "allow",
                "updatedInput": {"questions": questions, "answers": by_text},
            });
            Ok((response, labels.join("; ")))
        }
        _ => Err("the answer does not fit the request".to_string()),
    }
}
