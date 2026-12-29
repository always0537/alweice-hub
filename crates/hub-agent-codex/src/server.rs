//! Talking to `codex app-server`: JSON-RPC, one message per line over stdio. Codex leaves
//! `"jsonrpc"` out of the lines it sends.

use std::path::Path;
use std::time::Duration;

use hub_agent_base::adapters::jsonrpc::{Header, RpcClient};
use hub_agent_base::session::{AgentCtx, DriverError, StdioProcess, Variables};
use serde_json::{Value, json};
use tokio::process::Command;

use super::Codex;

/// The `clientInfo.name` sent in `initialize`.
pub(super) const CLIENT_NAME: &str = "alweice-hub";

/// How long a short-lived process may take to end once its stdin is closed before it is
/// killed.
pub(super) const END_WAIT: Duration = Duration::from_secs(3);

/// `codex app-server` in `cwd`: no shell, the one fixed argument. The account's folder is that of
/// `dir`, whatever `variables` say.
fn command(exe: &Path, cwd: &Path, dir: Option<&Path>, variables: &Variables) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("app-server").current_dir(cwd);
    variables.give_to(&mut cmd);
    set_account(&mut cmd, dir);
    cmd
}

/// The account's folder goes in `CODEX_HOME`; for the default folder it is removed, so a value
/// in the environment Hub was started from cannot point the process at another account.
pub(super) fn set_account(cmd: &mut Command, dir: Option<&Path>) {
    match dir {
        Some(dir) => cmd.env("CODEX_HOME", dir),
        None => cmd.env_remove("CODEX_HOME"),
    };
}

/// Finds `codex` on PATH and starts `codex app-server` in `cwd` for the account in `ctx`. Only a
/// conversation is given `variables`.
pub(super) fn spawn(
    ctx: AgentCtx<'_>,
    cwd: &Path,
    variables: &Variables,
) -> Result<RpcClient, DriverError> {
    let exe = ctx.env.find_cli(&Codex).ok_or(DriverError::CliNotFound)?;
    let process = StdioProcess::spawn(command(&exe, cwd, ctx.dir, variables))
        .map_err(|e| DriverError::Spawn(e.to_string()))?;
    Ok(RpcClient::new(process, Header::Optional))
}

/// Sends a request and waits for its response; notifications meanwhile are dropped. A JSON-RPC
/// error is `Rejected`, the process ending first `Spawn`.
pub(super) async fn call(
    client: &mut RpcClient,
    method: &str,
    params: Value,
) -> Result<Value, DriverError> {
    client
        .call(method, params, |_, _| {})
        .await?
        .map_err(|e| DriverError::Rejected(e.message))
}

/// Sends `initialize`, waits for its response and sends `initialized`. Returns the result of
/// `initialize`.
pub(super) async fn handshake(client: &mut RpcClient) -> Result<Value, DriverError> {
    let params = json!({
        "clientInfo": {"name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION")},
        "capabilities": {"experimentalApi": true},
    });
    let result = call(client, "initialize", params).await?;
    if result.get("userAgent").is_none() {
        return Err(DriverError::Protocol(
            "initialize response has no userAgent".to_string(),
        ));
    }
    // Codex sends this notification without params; `notify` always writes the key, and
    // Codex 0.149.1 takes `null` as none.
    client.notify("initialized", Value::Null).await?;
    Ok(result)
}

/// A `codex app-server` started for a few requests, past its handshake. Dropping it kills it
/// and everything it started.
pub(super) struct ShortLived {
    client: RpcClient,
}

impl ShortLived {
    /// Starts one in the home folder: the working folder of a conversation may have been
    /// deleted, and a process started only to read records has no business in a project
    /// folder.
    pub async fn start(ctx: AgentCtx<'_>) -> Result<ShortLived, DriverError> {
        Self::start_in(ctx, &ctx.env.home).await
    }

    pub async fn start_in(ctx: AgentCtx<'_>, dir: &Path) -> Result<ShortLived, DriverError> {
        let mut client = spawn(ctx, dir, &Variables::default())?;
        handshake(&mut client).await?;
        Ok(ShortLived { client })
    }

    /// [`call`] on this process.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, DriverError> {
        call(&mut self.client, method, params).await
    }

    /// The connection itself, for a reader that a live conversation uses too.
    pub fn client(&mut self) -> &mut RpcClient {
        &mut self.client
    }

    /// Closes stdin, gives the process 3 seconds to end, then kills it.
    pub async fn end(self) {
        self.client.end(END_WAIT).await;
    }
}

#[cfg(test)]
mod tests;
