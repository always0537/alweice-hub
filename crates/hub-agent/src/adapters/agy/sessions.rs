//! Reading agy's sessions through short-lived `agy acp` processes: each call starts one, asks
//! what it needs and ends it.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;

use super::Agy;
use super::acp::{AcpClient, AcpMessage, METHOD_NOT_FOUND, RpcError};
use super::rfc3339;
use crate::AgentEnv;
use crate::session::{DriverError, ExistingSession, StdioProcess};

/// How long a process may take to end once its stdin is closed before it is killed.
const END_WAIT: Duration = Duration::from_secs(3);

/// A running `agy acp`, initialized. Dropping it kills it and everything it started.
pub(super) struct ShortLived {
    client: AcpClient,
}

impl ShortLived {
    /// Finds `agy` on PATH, runs `agy acp` in the home folder and initializes it.
    ///
    /// The home folder, not the session's working folder: the requests that need a folder
    /// carry it, the working folder may have been deleted, and a process started only to read
    /// records has no business in a project folder.
    pub(super) async fn start(env: &AgentEnv) -> Result<ShortLived, DriverError> {
        let exe = env.find_cli(&Agy).ok_or(DriverError::CliNotFound)?;
        let mut cmd = Command::new(exe);
        cmd.arg("acp").current_dir(&env.home);
        let process = StdioProcess::spawn(cmd).map_err(|e| DriverError::Spawn(e.to_string()))?;
        let mut agy = ShortLived {
            client: AcpClient::new(process),
        };
        // No `fs` or `terminal`: agy reads files and runs commands itself.
        let params = json!({"protocolVersion": 1, "clientCapabilities": {}});
        let result = agy
            .request("initialize", params, |_, _| {})
            .await?
            .map_err(|e| DriverError::Protocol(e.message))?;
        if result.get("protocolVersion").is_none() {
            return Err(DriverError::Protocol(
                "initialize response has no protocolVersion".to_string(),
            ));
        }
        Ok(agy)
    }

    /// Sends a request and waits for its response. Meanwhile requests from agy are refused
    /// with `-32601` at once, and notifications are handed to `on_notification`. The process
    /// ending first is `Err(Spawn(<why>))`.
    pub(super) async fn request(
        &mut self,
        method: &str,
        params: Value,
        mut on_notification: impl FnMut(&str, &Value),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        let Ok(id) = self.client.send_request(method, params).await else {
            return Err(self.ended().await);
        };
        loop {
            match self.client.next_message().await {
                None => return Err(self.ended().await),
                Some(AcpMessage::Response { id: got, result }) if got == id => return Ok(result),
                Some(AcpMessage::Response { .. }) => {}
                Some(AcpMessage::Request { id, .. }) => {
                    // Failing to send means the process is ending: its stdout says so next.
                    let _ = self
                        .client
                        .respond_error(&id, METHOD_NOT_FOUND, "Method not found")
                        .await;
                }
                Some(AcpMessage::Notification { method, params }) => {
                    on_notification(&method, &params);
                }
            }
        }
    }

    /// Why the process ended before it answered.
    async fn ended(&mut self) -> DriverError {
        let exit = self.client.process().wait_exit().await;
        DriverError::Spawn(exit.reason().unwrap_or_else(|| "exit code 0".to_string()))
    }

    /// Closes stdin, gives the process 3 seconds to end, then kills it.
    pub(super) async fn end(mut self) {
        let process = self.client.process();
        process.close_stdin();
        if tokio::time::timeout(END_WAIT, process.wait_exit())
            .await
            .is_err()
        {
            process.kill();
        }
    }
}

/// What agy writes as `updatedAt` when it has no time: `0001-01-01T00:00:00Z`.
const NO_TIME: i64 = -62_135_596_800;

/// The entries of `session/list`, as agy gives them.
async fn list(agy: &mut ShortLived) -> Result<Vec<Value>, DriverError> {
    let result = agy
        .request("session/list", json!({}), |_, _| {})
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    match result {
        Value::Object(mut result) => match result.remove("sessions") {
            Some(Value::Array(sessions)) => Ok(sessions),
            _ => Err(DriverError::Protocol(
                "session/list result has no sessions list".to_string(),
            )),
        },
        _ => Err(DriverError::Protocol(
            "session/list result is not an object".to_string(),
        )),
    }
}

/// What a folder is compared by: its normalized spelling's key. agy writes some folders as
/// `/C:/Users/...`; the `/` before the drive letter is dropped first. `None` when it is not an
/// absolute path.
fn dir_key_of(raw: &str, home: &Path) -> Option<String> {
    let b = raw.as_bytes();
    let raw = if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        &raw[1..]
    } else {
        raw
    };
    hub_platform::normalize_dir(raw, home)
        .ok()
        .map(|normalized| hub_platform::dir_key(&normalized))
}

/// An entry's title: empty when it has none.
fn title_of(entry: &Value) -> String {
    entry
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// An entry's last change in unix seconds: `None` when missing, not RFC 3339, or agy's
/// "no time".
fn updated_at_of(entry: &Value) -> Option<i64> {
    entry
        .get("updatedAt")
        .and_then(Value::as_str)
        .and_then(rfc3339::parse)
        .filter(|&secs| secs != NO_TIME)
}

/// The sessions agy lists for exactly `cwd` (normalized; sub-folders are other folders), in
/// the order agy gives them. agy leaves sub-conversations out of the list itself.
pub(super) async fn list_existing(
    env: &AgentEnv,
    cwd: &Path,
) -> Result<Vec<ExistingSession>, DriverError> {
    let mut agy = ShortLived::start(env).await?;
    let listed = list(&mut agy).await;
    agy.end().await;
    let wanted =
        dir_key_of(&cwd.to_string_lossy(), &env.home).unwrap_or_else(|| hub_platform::dir_key(cwd));
    Ok(listed?
        .iter()
        .filter(|entry| {
            entry
                .get("cwd")
                .and_then(Value::as_str)
                .and_then(|raw| dir_key_of(raw, &env.home))
                .is_some_and(|key| key == wanted)
        })
        .filter_map(|entry| {
            Some(ExistingSession {
                agent_session_id: entry.get("sessionId")?.as_str()?.to_string(),
                title: title_of(entry),
                updated_at: updated_at_of(entry),
            })
        })
        .collect())
}
