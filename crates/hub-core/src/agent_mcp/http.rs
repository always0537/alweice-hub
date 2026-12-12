//! `POST /mcp` (I4): the stateless subset of MCP's Streamable HTTP transport. One JSON-RPC 2.0
//! object per request, answered with `application/json`; no `Mcp-Session-Id`, no SSE, no
//! batches. The path is outside `/api`: no sign-in, only the Host check, and the key of a
//! running launch as the Bearer token.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Value, json};

use super::AgentMcp;
use crate::auth;
use crate::server::AppState;

pub const MCP_PATH: &str = "/mcp";

/// The protocol versions answered as asked, newest first; any other gets the first.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

const INSTRUCTIONS: &str = "Tools of Alweice Hub. When to use them without being asked is in the Alweice Hub guide in your instructions; how to use each one is in its description.";

const NOT_STARTED_BY_HUB: i64 = -32001;
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// A JSON-RPC error answer.
fn error(status: u16, id: Value, code: i64, message: &str) -> (u16, Option<Value>) {
    (
        status,
        Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})),
    )
}

fn result(id: Value, result: Value) -> (u16, Option<Value>) {
    (
        200,
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result})),
    )
}

fn text_result(text: String, is_error: bool) -> Value {
    let mut r = json!({"content": [{"type": "text", "text": text}]});
    if is_error {
        r["isError"] = Value::Bool(true);
    }
    r
}

impl AgentMcp {
    /// Answers one request: the HTTP status and the JSON body (`None`: no body). `key` is the
    /// Bearer token of the request, if it had one. The key is checked before the body is read.
    pub(crate) async fn answer(&self, key: Option<&str>, body: &[u8]) -> (u16, Option<Value>) {
        let Some((ctx, tools)) = key.and_then(|k| self.launch_of(k)) else {
            return error(
                401,
                Value::Null,
                NOT_STARTED_BY_HUB,
                "Not started by Alweice Hub for a running conversation.",
            );
        };
        let Ok(message) = serde_json::from_slice::<Value>(body) else {
            return error(400, Value::Null, PARSE_ERROR, "Parse error");
        };
        let Some(request) = message
            .as_object()
            .filter(|m| m.get("jsonrpc") == Some(&json!("2.0")))
        else {
            return error(400, Value::Null, INVALID_REQUEST, "Invalid Request");
        };
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return error(400, Value::Null, INVALID_REQUEST, "Invalid Request");
        };
        // A notification: nothing to answer.
        let Some(id) = request.get("id").cloned() else {
            return (202, None);
        };
        let params = request.get("params");
        match method {
            "initialize" => {
                let asked = params
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str);
                let version = PROTOCOL_VERSIONS
                    .into_iter()
                    .find(|v| Some(*v) == asked)
                    .unwrap_or(PROTOCOL_VERSIONS[0]);
                result(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {}},
                        "serverInfo": {
                            "name": hub_agent::agent_mcp::SERVER_NAME,
                            "version": self.version,
                        },
                        "instructions": INSTRUCTIONS,
                    }),
                )
            }
            "ping" => result(id, json!({})),
            "tools/list" => {
                let list: Vec<Value> = tools
                    .iter()
                    .map(|t| {
                        json!({
                            "name": t.name(),
                            "description": t.description(),
                            "inputSchema": t.input_schema(),
                        })
                    })
                    .collect();
                result(id, json!({"tools": list}))
            }
            "tools/call" => {
                let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
                    return error(200, id, INVALID_PARAMS, "Invalid params");
                };
                let Some(tool) = tools.iter().find(|t| t.name() == name) else {
                    return result(id, text_result(format!("Unknown tool: {name}"), true));
                };
                let args = params
                    .and_then(|p| p.get("arguments"))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let outcome = match tool.call(&ctx, args).await {
                    super::ToolOutcome::Ok(text) => text_result(text, false),
                    super::ToolOutcome::Err(text) => text_result(text, true),
                };
                result(id, outcome)
            }
            _ => error(200, id, METHOD_NOT_FOUND, "Method not found"),
        }
    }
}

/// The `POST /mcp` route.
pub(crate) async fn handle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (status, body) = state.agent_mcp.answer(auth::bearer(&headers), &body).await;
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    match body {
        Some(body) => (status, Json(Envelope::of(&body))).into_response(),
        None => status.into_response(),
    }
}

/// A JSON-RPC answer with its members in the usual order (`jsonrpc`, `id`, then `result` or
/// `error`); `serde_json` would sort them.
#[derive(Serialize)]
struct Envelope<'a> {
    jsonrpc: &'a Value,
    id: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a Value>,
}

impl<'a> Envelope<'a> {
    fn of(answer: &'a Value) -> Envelope<'a> {
        Envelope {
            jsonrpc: &answer["jsonrpc"],
            id: &answer["id"],
            result: answer.get("result"),
            error: answer.get("error"),
        }
    }
}
