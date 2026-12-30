//! The control requests Claude Code sends the Hub, and the answers the Hub writes back on its
//! stdin: the person's answers to `can_use_tool` (a permission, `AskUserQuestion`'s questions,
//! `ExitPlanMode`'s plan), and the Hub's own to everything else. The Hub registers one Stop
//! hook ([`STOP_HOOK`]), answered with `{}`; any other callback id gets what the SDK answers
//! when it has none.

use hub_agent_base::session::{Answer, OptionRole, Question, Request, RequestKind, RequestOption};
use serde_json::{Value, json};

use crate::tool_title::tool_title;

/// The callback id of the Hub's one hook, a Stop hook (DESIGN-19 I3): the SDK numbers its
/// callbacks `hook_<n>` from 0 in the order it registers them, and the Hub registers one.
pub(super) const STOP_HOOK: &str = "hook_0";

/// The `hooks` of the Hub's `initialize` request: one Stop matcher with [`STOP_HOOK`].
///
/// ported from claude-agent-sdk 0.2.193 _internal/query.py Query.initialize (hooks_config:
/// one matcher, no timeout or on_failure; the callback id is `f"hook_{self.next_callback_id}"`,
/// and the Hub's one callback is the SDK's first)
pub(super) fn hooks() -> Value {
    json!({"Stop": [{"matcher": null, "hookCallbackIds": [STOP_HOOK]}]})
}

/// A control request the Hub answers at once, and the answer: the line to write on stdin.
/// `None` when the request gets no answer (see [`answer_at_once`]).
pub(super) type AtOnce = Option<Value>;

/// The success answer to the control request `request_id`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request (the
/// `success_response` it writes)
pub(super) fn success(request_id: &Value, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": response},
    })
}

/// The error answer to the control request `request_id`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request (the
/// `error_response` it writes)
pub(super) fn error(request_id: &Value, text: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "error", "request_id": request_id, "error": text},
    })
}

/// Whether Python reads `value` as true (`not value` is false): everything but `null`,
/// `false`, `0`, `""`, `[]` and `{}`.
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

/// `value` as Python's `str()` writes it in an f-string, for the JSON values that can occur:
/// a string as it is, `None`, `True`, `False`, a number as JSON writes it. (A list or an
/// object, which no field read here holds, is written as JSON.)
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

/// The answer to a control request the Hub does not ask anyone about: every one but
/// `can_use_tool`. The Hub registers one Stop hook, answered with `{}`; any other callback id
/// gets what the SDK answers when it has none. The Hub has no SDK MCP servers, so
/// `mcp_message` gets what the SDK answers when it has none; a subtype the SDK has no branch
/// for gets its error, so the CLI never waits on it.
///
/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request and
/// _handle_sdk_mcp_request (the branches for no registered hook and no SDK MCP server)
///
/// The Stop hook: ported from claude-agent-sdk 0.2.193 _internal/query.py
/// _handle_control_request (hook_callback: the callback's output, through
/// `_convert_hook_output_for_cli`, is the success `response`). The Hub's callback returns `{}`
/// (it neither blocks nor changes the turn, DESIGN-19 I3), so there is no `async_` or
/// `continue_` to convert; the answer is queued in the same `take_line` that read the
/// request, as the CLI waits for it. What the hook's input says is read by the caller.
///
/// A request without `request_id`, `request` or `request.subtype` gets no answer: the SDK
/// reads those three before its `try`, so the `KeyError` ends its handler without writing
/// anything (and without a `request_id` there is nothing to answer to).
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

/// The message of a refused permission (K119).
pub(super) const DENY_MESSAGE: &str = "The user denied this.";
/// The message of a plan sent back to planning (K119).
pub(super) const KEEP_PLANNING_MESSAGE: &str = "The user wants to keep planning.";

/// The `response` of the answer to a request the person passed over for a new message.
///
/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (the
/// `PermissionResultDeny` shape); the text is the Hub's own.
pub(super) fn not_answered() -> Value {
    json!({
        "behavior": "deny",
        "message": "The user sent a new message instead of answering.",
    })
}

/// The `response` of the answer to `asked` when the person answered it with a message, `words`,
/// which was sent as a prompt. Only the main agent reads prompts, so a subagent gets the words
/// here.
///
/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (the
/// `PermissionResultDeny` shape; `agent_id` is only there for a subagent); the text is the
/// Hub's own.
pub(super) fn replied(asked: &Asked, words: &str) -> Value {
    if !asked.by_subagent {
        return not_answered();
    }
    json!({
        "behavior": "deny",
        "message": format!("The user did not allow this and replied: {words}"),
    })
}

/// A `can_use_tool` request waiting for the person's answer.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    /// Its `request_id` as the CLI wrote it, to answer with.
    pub request_id: Value,
    pub kind: RequestKind,
    /// The tool's input, sent back as `updatedInput`.
    pub input: Value,
    /// Its `permission_suggestions`, in order: option `s<i>` is the `i`-th.
    pub suggestions: Vec<Value>,
    pub options: Vec<RequestOption>,
    /// Whether a subagent asks (it has an `agent_id`).
    pub by_subagent: bool,
}

/// What a control request from the CLI calls for.
pub(super) enum Incoming {
    /// Write this answer at once.
    Answer(Value),
    /// Ask the person.
    Ask(Box<(Request, Asked)>),
    /// Nothing (see [`answer_at_once`]).
    Nothing,
}

/// What a control request from the CLI calls for: `can_use_tool` asks the person, every other
/// one is answered at once ([`answer_at_once`]).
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

/// The text of a request id, as the Hub keys it.
pub(super) fn id_text(request_id: &Value) -> String {
    py_str(request_id)
}

/// Checks a permission suggestion the way the SDK reads it, before asking anyone.
///
/// ported from claude-agent-sdk 0.2.190 types.py PermissionUpdate.from_dict (the keys it
/// requires: `type`, and `toolName` in each rule when `rules` is set; a `KeyError` there makes
/// `_handle_control_request` answer the whole request with an error)
///
/// Difference, on purpose: a suggestion that is not an object, or `rules` that is not a list,
/// is an error here with a text of the Hub's; the SDK fails on those too, with Python's
/// `AttributeError` or `TypeError` text.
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

/// A JSON value as a label shows it: a string as it is, anything else as JSON.
fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// What a permission suggestion allows, for its option's label (K119): each rule as
/// `<toolName>(<ruleContent>)`, a mode as `mode <mode>`, folders as they are, else its type.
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

/// The request to show for a `can_use_tool`, and what answering it needs.
///
/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (up
/// to the callback: `input`, then the suggestions, then `tool_name` are read, a missing one
/// answered with its `KeyError` text; of the rest of the context only `agent_id` is used). The
/// callback is the person: the options are the protocol's two answers (allow, deny) and one
/// allow per suggestion (DESIGN-05 I1); `AskUserQuestion` takes its answers in `updatedInput`,
/// as Claude Code's documentation describes it, the person's own words in place of a label.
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

/// A permission suggestion as the answer sends it back, or `None` when it lacks a field its
/// type needs (the answer then has no `updatedPermissions` at all).
///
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

/// The `response` of the answer to `asked`, and the label of the answer.
///
/// ported from claude-agent-sdk 0.2.205 _internal/permissions.py answer_permission_request (the
/// `PermissionResultAllow` and `PermissionResultDeny` shapes: `updatedInput` is the original
/// input unless the answer changes it, `updatedPermissions` only when given)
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
                    let message = match asked.kind {
                        RequestKind::Plan => KEEP_PLANNING_MESSAGE,
                        _ => DENY_MESSAGE,
                    };
                    json!({"behavior": "deny", "message": message})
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
