//! The control requests Claude Code sends the Hub, and the answers the Hub writes back on its
//! stdin.

use serde_json::{Value, json};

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
/// `can_use_tool`. The Hub registers no hooks and has no SDK MCP servers, so `hook_callback`
/// and `mcp_message` get what the SDK answers when it has none; a subtype the SDK has no
/// branch for gets its error, so the CLI never waits on it.
///
/// ported from claude-agent-sdk 0.2.190 _internal/query.py _handle_control_request and
/// _handle_sdk_mcp_request (the branches for no registered hook and no SDK MCP server)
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
