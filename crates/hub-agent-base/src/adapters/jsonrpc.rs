use std::time::Duration;

use serde_json::{Value, json};

use crate::session::{DriverError, ExitInfo, LineOrExit, StdioProcess};

pub const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    Required,
    /// `codex app-server` leaves `jsonrpc` out of what it sends.
    Optional,
}

pub struct RpcClient {
    process: StdioProcess,
    header: Header,
    next_id: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RpcMessage {
    Response {
        id: u64,
        result: Result<Value, RpcError>,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum MessageOrExit {
    Message(RpcMessage),
    Exited(ExitInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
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

    pub fn next_id(&self) -> u64 {
        self.next_id
    }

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

    pub async fn next_message(&mut self) -> Option<RpcMessage> {
        loop {
            let line = self.process.next_line().await?;
            if let Some(message) = parse(line, self.header) {
                return Some(message);
            }
        }
    }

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

    async fn ended(&mut self) -> DriverError {
        let exit = self.process.wait_exit().await;
        DriverError::Spawn(exit.reason().unwrap_or_else(|| "exit code 0".to_string()))
    }

    pub async fn end(mut self, wait: Duration) {
        self.process.close_stdin();
        if tokio::time::timeout(wait, self.process.wait_exit())
            .await
            .is_err()
        {
            self.process.kill();
        }
    }

    pub fn kill(&mut self) {
        self.process.kill();
    }

    pub fn process(&mut self) -> &mut StdioProcess {
        &mut self.process
    }
}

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
