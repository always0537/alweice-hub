//! The account e-mail, asked from a short-lived `codex app-server` with `account/read`.
//!
//! `account/read` gives an e-mail only for a ChatGPT sign-in (and it may be null); API key and
//! Amazon Bedrock sign-ins have none, and `account` is null when signed out (Codex 0.149.1).
//! Anything else, a failed start or an error included, is no e-mail and is not logged.

use hub_agent_base::session::AgentCtx;
use serde_json::{Value, json};

use super::server::ShortLived;

/// The e-mail in the result of `account/read`. Only the type and the e-mail are read.
fn email_of(result: &Value) -> Option<String> {
    let account = result.get("account")?;
    if account.get("type")?.as_str()? != "chatgpt" {
        return None;
    }
    hub_agent_base::account::clean_email(account.get("email")?.as_str()?)
}

/// The account's e-mail. Takes no time limit of its own: the caller drops it when it gives up,
/// and dropping the process kills it.
pub(super) async fn email(ctx: AgentCtx<'_>) -> Option<String> {
    let mut server = ShortLived::start(ctx).await.ok()?;
    // `refreshToken: false`: only what Codex already has, never a token refresh.
    let result = server
        .call("account/read", json!({ "refreshToken": false }))
        .await;
    server.end().await;
    email_of(&result.ok()?)
}

#[cfg(test)]
mod tests;
