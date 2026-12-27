//! Renaming a Codex conversation that is not running, through a short-lived `codex app-server`
//! (ADR-31-3). Codex keeps names in its own index rather than in the record; `thread/name/set`
//! is its public way to write one, and it works on a conversation it has not loaded without
//! loading it.

use hub_agent_base::session::{AgentCtx, DriverError, Renamed, valid_session_id};
use serde_json::json;

use super::server::ShortLived;

/// Gives the conversation `id` the name `title`, as it is. Codex's errors come back as they
/// are: a refusal is `Rejected`, never `HistoryMissing`, so the caller sees why.
pub(super) async fn rename(
    ctx: AgentCtx<'_>,
    id: &str,
    title: &str,
) -> Result<Renamed, DriverError> {
    if !valid_session_id(id) {
        return Err(DriverError::HistoryMissing);
    }
    let mut codex = ShortLived::start(ctx).await?;
    let set = codex
        .call("thread/name/set", json!({"threadId": id, "name": title}))
        .await;
    codex.end().await;
    set.map(|_| Renamed::Done)
}

#[cfg(test)]
mod tests;
