//! Signing in to Codex with a device code, through a `codex app-server` of its own (as of
//! Codex 0.149.1): `account/login/start` answers with a link and a code, and
//! `account/login/completed` says how it went once the user has typed the code there.

use std::time::Duration;

use hub_agent_base::adapters::jsonrpc::{METHOD_NOT_FOUND, MessageOrExit, RpcClient, RpcMessage};
use hub_agent_base::adapters::sign_in::LINK_LIMIT;
use hub_agent_base::make_default_dir;
use hub_agent_base::session::{AgentCtx, DriverError, Variables};
use hub_agent_base::sign_in::{SignInError, SignInIo, SignInStep};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout, timeout_at};

use super::Codex;
use super::server::{END_WAIT, handshake, spawn};

#[cfg(test)]
mod tests;

/// How long a process that gave no usable answer may take to be seen ending: its pipes close a
/// moment before it does.
const EXIT_GRACE: Duration = Duration::from_millis(500);

struct Login {
    id: String,
    url: String,
    code: String,
}

impl Login {
    fn from_result(result: &Value) -> Option<Login> {
        let field = |name: &str| {
            let value = result.get(name)?.as_str()?;
            (!value.is_empty()).then(|| value.to_string())
        };
        Some(Login {
            id: field("loginId")?,
            // The web app makes it a link.
            url: field("verificationUrl").filter(|url| url.starts_with("https://"))?,
            code: field("userCode")?,
        })
    }
}

pub(super) async fn sign_in(ctx: AgentCtx<'_>, io: SignInIo) -> Result<(), SignInError> {
    sign_in_within(ctx, io, LINK_LIMIT).await
}

/// `limit` is for the link and the code, from the start of the process; after that the user
/// has as long as Codex gives.
async fn sign_in_within(
    ctx: AgentCtx<'_>,
    io: SignInIo,
    limit: Duration,
) -> Result<(), SignInError> {
    // Before the folder is made: no Codex, nothing left on disk.
    ctx.env.find_cli(&Codex).ok_or(SignInError::CliNotFound)?;
    make_default_dir(&Codex, ctx).map_err(|_| SignInError::Start)?;
    let deadline = Instant::now() + limit;
    let mut client = spawn(ctx, &ctx.env.home, &Variables::default()).map_err(|e| match e {
        DriverError::CliNotFound => SignInError::CliNotFound,
        _ => SignInError::Start,
    })?;
    let Ok(Some(login)) = timeout_at(deadline, start_login(&mut client)).await else {
        return Err(no_login(&mut client).await);
    };
    let _ = io.steps.send(SignInStep::EnterCode {
        url: login.url,
        code: login.code,
    });
    wait_completed(&mut client, &login.id).await?;
    // Ended by itself, not killed: by then it has written its credentials.
    client.end(END_WAIT).await;
    Ok(())
}

/// `None` for every failure; [`no_login`] tells them apart.
async fn start_login(client: &mut RpcClient) -> Option<Login> {
    handshake(client).await.ok()?;
    let params = json!({"type": "chatgptDeviceCode"});
    let result = client
        .call("account/login/start", params, |_, _| {})
        .await
        .ok()?
        .ok()?;
    Login::from_result(&result)
}

/// Why there is no login: the process ended, or it runs but gave nothing to use.
async fn no_login(client: &mut RpcClient) -> SignInError {
    match timeout(EXIT_GRACE, client.process().wait_exit()).await {
        Ok(exit) => SignInError::Ended { code: exit.code },
        Err(_) => SignInError::NoLink,
    }
}

async fn wait_completed(client: &mut RpcClient, login_id: &str) -> Result<(), SignInError> {
    loop {
        match client.next_message_or_exit().await {
            MessageOrExit::Exited(exit) => return Err(SignInError::Ended { code: exit.code }),
            MessageOrExit::Message(RpcMessage::Notification { method, params })
                if method == "account/login/completed"
                    && params.get("loginId").and_then(Value::as_str) == Some(login_id) =>
            {
                return match params.get("success").and_then(Value::as_bool) {
                    Some(true) => Ok(()),
                    _ => Err(SignInError::Refused),
                };
            }
            MessageOrExit::Message(RpcMessage::Request { id, .. }) => {
                // Failing to send means the process is ending, which is seen next.
                let _ = client
                    .respond_error(&id, METHOD_NOT_FOUND, "Method not found")
                    .await;
            }
            MessageOrExit::Message(_) => {}
        }
    }
}
