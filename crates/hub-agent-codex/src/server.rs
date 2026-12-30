//! Codex leaves `"jsonrpc"` out of the lines it sends.

use std::path::Path;
use std::time::Duration;

use hub_agent_base::adapters::jsonrpc::{Header, RpcClient};
use hub_agent_base::session::{AgentCtx, DriverError, StdioProcess, Variables};
use serde_json::{Value, json};
use tokio::process::Command;

use super::Codex;

pub(super) const CLIENT_NAME: &str = "alweice-hub";

pub(super) const END_WAIT: Duration = Duration::from_secs(3);

fn command(exe: &Path, cwd: &Path, dir: Option<&Path>, variables: &Variables) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("app-server").current_dir(cwd);
    variables.give_to(&mut cmd);
    set_account(&mut cmd, dir);
    cmd
}

/// A `CODEX_HOME` in the environment the Hub was started from would point at another account.
pub(super) fn set_account(cmd: &mut Command, dir: Option<&Path>) {
    match dir {
        Some(dir) => cmd.env("CODEX_HOME", dir),
        None => cmd.env_remove("CODEX_HOME"),
    };
}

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
    // Codex 0.149.1 takes `null` params as none.
    client.notify("initialized", Value::Null).await?;
    Ok(result)
}

pub(super) struct ShortLived {
    client: RpcClient,
}

impl ShortLived {
    pub async fn start(ctx: AgentCtx<'_>) -> Result<ShortLived, DriverError> {
        Self::start_in(ctx, &ctx.env.home).await
    }

    pub async fn start_in(ctx: AgentCtx<'_>, dir: &Path) -> Result<ShortLived, DriverError> {
        let mut client = spawn(ctx, dir, &Variables::default())?;
        handshake(&mut client).await?;
        Ok(ShortLived { client })
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, DriverError> {
        call(&mut self.client, method, params).await
    }

    pub fn client(&mut self) -> &mut RpcClient {
        &mut self.client
    }

    pub async fn end(self) {
        self.client.end(END_WAIT).await;
    }
}

#[cfg(test)]
mod tests;
