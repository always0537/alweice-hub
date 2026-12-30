//! The messages of MCP (Streamable HTTP, JSON-RPC 2.0).

use hub_base::tool::PROTOCOL_VERSIONS;
use serde::Serialize;
use serde_json::{Value, json};

use crate::errors::said;

/// The version the Hub asks for.
const VERSION: &str = "2025-06-18";

/// The most bytes of a result as JSON: a machine that passes it on takes 1 MiB in all.
const RESULT_LIMIT: usize = 921_600;

/// What a tool answered, as the agent gets it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpResult {
    pub content: Vec<Value>,
    pub is_error: bool,
}

/// What came back for a request.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Message {
    Result(Value),
    /// What the service says of its error.
    Error(String),
}

pub(crate) const BRAND: &str = "Alweice";

pub(crate) fn request(id: u64, method: &str, params: Value) -> Vec<u8> {
    let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    message.to_string().into_bytes()
}

pub(crate) fn initialize(id: u64) -> Vec<u8> {
    let params = json!({
        "protocolVersion": VERSION,
        "capabilities": {},
        "clientInfo": { "name": BRAND, "version": env!("CARGO_PKG_VERSION") },
    });
    request(id, "initialize", params)
}

pub(crate) fn initialized() -> Vec<u8> {
    let message = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    message.to_string().into_bytes()
}

/// The version `result` of `initialize` settles on, if the Hub knows it.
pub(crate) fn version(result: &Value) -> Option<&'static str> {
    let version = result["protocolVersion"].as_str();
    PROTOCOL_VERSIONS.into_iter().find(|v| Some(*v) == version)
}

/// Whether `data` answers request `id`: a request of the service may have the same one.
pub(crate) fn is_answer(data: &[u8], id: u64) -> bool {
    serde_json::from_slice::<Value>(data).is_ok_and(|message| {
        message["id"] == id && (message.get("result").is_some() || message.get("error").is_some())
    })
}

/// The answer to request `id` in `body`; `None` when it makes no sense.
pub(crate) fn read(body: &[u8], id: u64) -> Option<Message> {
    let mut message: Value = serde_json::from_slice(body).ok()?;
    if let Some(error) = message.get("error").filter(|error| error.is_object()) {
        // A service that could not read the request does not know its id.
        let ours = message["id"] == id || message["id"].is_null();
        let text = said([error["message"].as_str()]);
        return ours.then(|| Message::Error(text.unwrap_or(format!("error {}", error["code"]))));
    }
    let ours = message["id"] == id && message["result"].is_object();
    ours.then(|| Message::Result(message["result"].take()))
}

impl McpResult {
    fn error(text: &str) -> McpResult {
        McpResult {
            content: vec![json!({ "type": "text", "text": text })],
            is_error: true,
        }
    }

    pub(crate) fn too_large() -> McpResult {
        McpResult::error("The answer is too large.")
    }

    /// `None` when `result` of `tools/call` is none.
    pub(crate) fn read(mut result: Value) -> Option<McpResult> {
        let is_error = result["isError"].as_bool().unwrap_or(false);
        let structured = result.get("structuredContent").filter(|s| !s.is_null());
        let structured = structured.map(Value::to_string);
        let content = match (result["content"].take(), structured) {
            (Value::Array(content), None) => content,
            (Value::Array(content), Some(_)) if !content.is_empty() => content,
            (_, Some(text)) => vec![json!({ "type": "text", "text": text })],
            (_, None) => return None,
        };
        let read = McpResult { content, is_error };
        let bytes = serde_json::to_vec(&read).map_or(usize::MAX, |json| json.len());
        Some(if bytes > RESULT_LIMIT {
            McpResult::too_large()
        } else {
            read
        })
    }
}

#[cfg(test)]
mod tests;
