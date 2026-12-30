//! Codex keeps names in its own index, not in the record; `thread/name/set` works on a
//! conversation it has not loaded, without loading it.

use hub_agent_base::session::{AgentCtx, DriverError, Renamed, valid_session_id};
use serde_json::json;

use super::server::ShortLived;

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
