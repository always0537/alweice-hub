//! A small JSON-RPC client for agent CLIs that speak it one message per line over a
//! [`StdioProcess`]: requests, notifications and responses both ways.
//!
//! A line is told apart by its keys: `method` and `id` is a request from the agent, `method`
//! without `id` a notification, no `method` with an integer `id` and a `result` or an `error` a
//! response to one of ours. A line of any other shape is skipped.
//!
//! What is sent always carries `"jsonrpc":"2.0"`. What is read depends on the [`Header`]:
//! agy (ACP) puts `"jsonrpc":"2.0"` on every line and is read with [`Header::Required`], which
//! skips a line without it; `codex app-server` leaves the field out of what it sends (it
//! accepts it on what it reads) and is read with [`Header::Optional`].

use std::time::Duration;

use serde_json::{Value, json};

use crate::session::{DriverError, ExitInfo, LineOrExit, StdioProcess};

/// The error code for a request the client does not know.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// Whether a line read must carry `"jsonrpc":"2.0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Header {
    /// A line without it is skipped.
    Required,
    /// Taken by its shape alone, whatever `jsonrpc` holds or whether it is there.
    Optional,
}

/// A JSON-RPC client on a running agent CLI.
pub(crate) struct RpcClient {
    process: StdioProcess,
    header: Header,
    /// The id of the next request; the first is 1.
    next_id: u64,
}

/// One message from the agent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RpcMessage {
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

/// What [`RpcClient::next_message_or_exit`] got.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MessageOrExit {
    Message(RpcMessage),
    /// The process has exited, and every message it printed was handed out before.
    Exited(ExitInfo),
}

/// The `error` of a JSON-RPC response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcClient {
    pub fn new(process: StdioProcess, header: Header) -> RpcClient {
        RpcClient {
            process,
            header,
            next_id: 1,
        }
    }

    /// The id the next [`request`](Self::request) takes, so a caller can note what it waits
    /// for before the write, which a cancelled caller may not see the end of.
    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Sends a request and returns its id (1, then 2, ...). Does not wait for the response.
    /// `Err(DriverError::Exited)` when it cannot be sent.
    pub async fn request(&mut self, method: &str, params: Value) -> Result<u64, DriverError> {
        let id = self.next_id;
        self.next_id += 1;
        self.process
            .send_line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        Ok(id)
    }

    pub async fn notify(&mut self, method: &str, params: Value) -> Result<(), DriverError> {
        self.process
            .send_line(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    pub async fn respond(&mut self, id: &Value, result: Value) -> Result<(), DriverError> {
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
    pub async fn next_message(&mut self) -> Option<RpcMessage> {
        loop {
            let line = self.process.next_line().await?;
            if let Some(message) = parse(line, self.header) {
                return Some(message);
            }
        }
    }

    /// The next message, or how the process ended once it has exited (K111): read through
    /// [`StdioProcess::next_line_or_exit`], so the exit is seen also while something the agent
    /// started still holds stdout. A live session reads only this way. Cancel-safe, as that is.
    pub async fn next_message_or_exit(&mut self) -> MessageOrExit {
        loop {
            match self.process.next_line_or_exit().await {
                LineOrExit::Line(line) => {
                    if let Some(message) = parse(line, self.header) {
                        return MessageOrExit::Message(message);
                    }
                }
                LineOrExit::Exited(info) => return MessageOrExit::Exited(info),
            }
        }
    }

    /// For short-lived processes: sends a request and waits for its response. Meanwhile
    /// requests from the agent are refused with `-32601` at once, and notifications are handed
    /// to `on_notification`. The process ending first is `Err(Spawn(<why>))`.
    ///
    /// Reads with [`Self::next_message`], so it sees the end only once stdout closes.
    pub async fn call(
        &mut self,
        method: &str,
        params: Value,
        mut on_notification: impl FnMut(&str, &Value),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        let Ok(id) = self.request(method, params).await else {
            return Err(self.ended().await);
        };
        loop {
            match self.next_message().await {
                None => return Err(self.ended().await),
                Some(RpcMessage::Response { id: got, result }) if got == id => return Ok(result),
                Some(RpcMessage::Response { .. }) => {}
                Some(RpcMessage::Request { id, .. }) => {
                    // Failing to send means the process is ending: its stdout says so next.
                    let _ = self
                        .respond_error(&id, METHOD_NOT_FOUND, "Method not found")
                        .await;
                }
                Some(RpcMessage::Notification { method, params }) => {
                    on_notification(&method, &params);
                }
            }
        }
    }

    /// Why the process ended before it answered.
    async fn ended(&mut self) -> DriverError {
        let exit = self.process.wait_exit().await;
        DriverError::Spawn(exit.reason().unwrap_or_else(|| "exit code 0".to_string()))
    }

    /// Closes stdin, gives the process `wait` to end, then kills it and everything it started.
    pub async fn end(mut self, wait: Duration) {
        self.process.close_stdin();
        if tokio::time::timeout(wait, self.process.wait_exit())
            .await
            .is_err()
        {
            self.process.kill();
        }
    }

    /// Kills the process and everything it started.
    pub fn kill(&mut self) {
        self.process.kill();
    }

    pub fn process(&mut self) -> &mut StdioProcess {
        &mut self.process
    }
}

/// The message a line holds; `None` when it is not one (see the module documentation).
fn parse(line: Value, header: Header) -> Option<RpcMessage> {
    let Value::Object(mut obj) = line else {
        return None;
    };
    if header == Header::Required && obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return None;
    }
    let params = obj.remove("params").unwrap_or(Value::Null);
    match (obj.remove("method"), obj.remove("id")) {
        (Some(Value::String(method)), Some(id)) => Some(RpcMessage::Request { id, method, params }),
        (Some(Value::String(method)), None) => Some(RpcMessage::Notification { method, params }),
        (None, Some(id)) => {
            let id = id.as_u64()?;
            let result = match (obj.remove("error"), obj.remove("result")) {
                (Some(error), _) => Err(rpc_error(&error)?),
                (None, Some(result)) => Ok(result),
                (None, None) => return None,
            };
            Some(RpcMessage::Response { id, result })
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

#[cfg(test)]
mod tests;
