//! A small ACP (Agent Client Protocol) client: JSON-RPC 2.0, one message per line, over a
//! [`StdioProcess`]. The short-lived `agy acp` processes that read sessions use it, and so do
//! live agy sessions.
//!
//! A line is told apart by its keys: `method` and `id` is a request from the agent, `method`
//! without `id` a notification, no `method` with an integer `id` and a `result` or an `error` a
//! response to one of ours. A line without `"jsonrpc":"2.0"`, or of any other shape, is skipped.

use serde_json::{Value, json};

use crate::session::{DriverError, ExitInfo, LineOrExit, StdioProcess};

/// The error code for a request the client does not know.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// A JSON-RPC client on a running agent CLI.
pub(crate) struct AcpClient {
    process: StdioProcess,
    /// The id of the next request; the first is 1.
    next_id: u64,
}

/// One message from the agent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AcpMessage {
    /// The response to a request we sent.
    Response {
        id: u64,
        result: Result<Value, RpcError>,
    },
    /// A request from the agent, which must be answered.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// A notification from the agent.
    Notification { method: String, params: Value },
}

/// What [`AcpClient::next_message_or_exit`] got.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MessageOrExit {
    Message(AcpMessage),
    /// The process has exited, and every message it printed was handed out before.
    Exited(ExitInfo),
}

/// The `error` of a JSON-RPC response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RpcError {
    pub code: i64,
    pub message: String,
}

// Live agy sessions (the next step) send notifications and answer agent requests with results;
// reading sessions does neither yet.
#[allow(dead_code)]
impl AcpClient {
    pub fn new(process: StdioProcess) -> AcpClient {
        AcpClient {
            process,
            next_id: 1,
        }
    }

    /// Sends a request and returns its id (1, then 2, ...). Does not wait for the response.
    /// `Err(DriverError::Exited)` when it cannot be sent.
    pub async fn send_request(&mut self, method: &str, params: Value) -> Result<u64, DriverError> {
        let id = self.next_id;
        self.next_id += 1;
        self.process
            .send_line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        Ok(id)
    }

    pub async fn send_notification(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<(), DriverError> {
        self.process
            .send_line(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    pub async fn respond_result(&mut self, id: &Value, result: Value) -> Result<(), DriverError> {
        self.process
            .send_line(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await
    }

    pub async fn respond_error(
        &mut self,
        id: &Value,
        code: i64,
        message: &str,
    ) -> Result<(), DriverError> {
        self.process
            .send_line(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": code, "message": message},
            }))
            .await
    }

    /// The next message; `None` at the end of stdout. Cancel-safe: it reads only through
    /// [`StdioProcess::next_line`] and keeps nothing between awaits.
    pub async fn next_message(&mut self) -> Option<AcpMessage> {
        loop {
            let line = self.process.next_line().await?;
            if let Some(message) = parse(line) {
                return Some(message);
            }
        }
    }

    /// The next message, or how the process ended once it has exited (K111): read through
    /// [`StdioProcess::next_line_or_exit`], so the exit is seen also while something agy started
    /// still holds stdout. A live session reads only this way. Cancel-safe, as that is.
    pub async fn next_message_or_exit(&mut self) -> MessageOrExit {
        loop {
            match self.process.next_line_or_exit().await {
                LineOrExit::Line(line) => {
                    if let Some(message) = parse(line) {
                        return MessageOrExit::Message(message);
                    }
                }
                LineOrExit::Exited(info) => return MessageOrExit::Exited(info),
            }
        }
    }

    pub fn process(&mut self) -> &mut StdioProcess {
        &mut self.process
    }
}

/// The message a line holds; `None` when it is not one (see the module documentation).
fn parse(line: Value) -> Option<AcpMessage> {
    let Value::Object(mut obj) = line else {
        return None;
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return None;
    }
    let params = obj.remove("params").unwrap_or(Value::Null);
    match (obj.remove("method"), obj.remove("id")) {
        (Some(Value::String(method)), Some(id)) => Some(AcpMessage::Request { id, method, params }),
        (Some(Value::String(method)), None) => Some(AcpMessage::Notification { method, params }),
        (None, Some(id)) => {
            let id = id.as_u64()?;
            let result = match (obj.remove("error"), obj.remove("result")) {
                (Some(error), _) => Err(rpc_error(&error)?),
                (None, Some(result)) => Ok(result),
                (None, None) => return None,
            };
            Some(AcpMessage::Response { id, result })
        }
        _ => None,
    }
}

/// A response's `error`: an object with an integer `code`; a missing `message` is empty.
fn rpc_error(error: &Value) -> Option<RpcError> {
    Some(RpcError {
        code: error.get("code")?.as_i64()?,
        message: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}
