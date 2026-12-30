//! `account/read` has an e-mail only for a ChatGPT sign-in, and it may be null (Codex 0.149.1).

use hub_agent_base::session::AgentCtx;
use serde_json::{Value, json};

use super::server::ShortLived;

fn email_of(result: &Value) -> Option<String> {
    let account = result.get("account")?;
    if account.get("type")?.as_str()? != "chatgpt" {
        return None;
    }
    hub_agent_base::account::clean_email(account.get("email")?.as_str()?)
}

pub(super) async fn email(ctx: AgentCtx<'_>) -> Option<String> {
    let mut server = ShortLived::start(ctx).await.ok()?;
    let result = server
        .call("account/read", json!({ "refreshToken": false }))
        .await;
    server.end().await;
    email_of(&result.ok()?)
}

#[cfg(test)]
mod tests;
