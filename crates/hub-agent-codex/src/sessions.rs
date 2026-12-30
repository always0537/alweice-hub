use std::path::Path;

use hub_agent_base::session::{
    AgentCtx, DriverError, ExistingSession, Item, LiveSession, Renamed, SessionDriver, StartSpec,
    Transcript, title_as_written, valid_session_id,
};
use serde_json::{Value, json};

use super::server::ShortLived;
use super::{history, live, rename};

/// Codex leaves out subagents' conversations (`subAgent…`) when they are not asked for.
const SOURCE_KINDS: [&str; 5] = ["cli", "vscode", "exec", "appServer", "unknown"];
const PAGE_SIZE: u64 = 100;

fn dir_key_of(raw: &str, home: &Path) -> Option<String> {
    hub_platform::normalize_dir(raw, home)
        .ok()
        .map(|normalized| hub_platform::dir_key(&normalized))
}

async fn list_threads(codex: &mut ShortLived, cwd: &str) -> Result<Vec<Value>, DriverError> {
    let mut threads = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut params = json!({
            "cwd": cwd,
            "sourceKinds": SOURCE_KINDS,
            "archived": false,
            "limit": PAGE_SIZE,
        });
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let mut result = codex.call("thread/list", params).await?;
        let Some(Value::Array(page)) = result.get_mut("data").map(Value::take) else {
            return Err(DriverError::Protocol(
                "thread/list result has no data list".to_string(),
            ));
        };
        threads.extend(page);
        let next = result.get("nextCursor").and_then(Value::as_str);
        match next {
            Some(next) if cursor.as_deref() != Some(next) => cursor = Some(next.to_string()),
            _ => return Ok(threads),
        }
    }
}

/// Codex never names a conversation itself: a `name` is the user's.
fn title_of(thread: &Value) -> Option<(String, bool)> {
    let text = |key: &str| {
        thread
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    text("name")
        .map(|name| (name, true))
        .or_else(|| text("preview").map(|preview| (title_as_written(&preview), false)))
}

fn updated_at_of(thread: &Value) -> Option<i64> {
    thread.get("updatedAt").and_then(Value::as_i64)
}

async fn list_existing(ctx: AgentCtx<'_>, cwd: &Path) -> Result<Vec<ExistingSession>, DriverError> {
    let mut codex = ShortLived::start(ctx).await?;
    let listed = list_threads(&mut codex, &cwd.to_string_lossy()).await;
    codex.end().await;
    let home = &ctx.env.home;
    let wanted =
        dir_key_of(&cwd.to_string_lossy(), home).unwrap_or_else(|| hub_platform::dir_key(cwd));
    Ok(listed?
        .iter()
        .filter(|thread| {
            thread
                .get("cwd")
                .and_then(Value::as_str)
                .and_then(|raw| dir_key_of(raw, home))
                .is_some_and(|key| key == wanted)
        })
        .filter_map(|thread| {
            let id = thread.get("id")?.as_str()?;
            valid_session_id(id).then(|| ExistingSession {
                agent_session_id: id.to_string(),
                title: title_of(thread).map(|(title, _)| title).unwrap_or_default(),
                updated_at: updated_at_of(thread),
            })
        })
        .collect())
}

async fn read_thread(
    codex: &mut ShortLived,
    id: &str,
    cwd: &Path,
) -> Result<(Value, Vec<Item>), DriverError> {
    let read = codex
        .call(
            "thread/read",
            json!({"threadId": id, "includeTurns": false}),
        )
        .await;
    let mut result = match read {
        Ok(result) => result,
        // Codex refuses a conversation it does not know.
        Err(DriverError::Rejected(_)) => return Err(DriverError::HistoryMissing),
        Err(e) => return Err(e),
    };
    let thread = result
        .get_mut("thread")
        .map(Value::take)
        .ok_or(DriverError::HistoryMissing)?;
    let items = history::read(codex.client(), &thread, cwd).await?;
    Ok((thread, items))
}

async fn transcript(ctx: AgentCtx<'_>, id: &str, cwd: &Path) -> Result<Transcript, DriverError> {
    if !valid_session_id(id) {
        return Err(DriverError::HistoryMissing);
    }
    let mut codex = ShortLived::start(ctx).await?;
    let read = read_thread(&mut codex, id, cwd).await;
    codex.end().await;
    let (thread, items) = read?;
    let title = title_of(&thread);
    Ok(Transcript {
        items,
        title_by_user: title.as_ref().is_some_and(|(_, by_user)| *by_user),
        title: title.map(|(title, _)| title),
        updated_at: updated_at_of(&thread),
    })
}

pub(super) struct CodexSessions;

pub(super) static CODEX_SESSIONS: CodexSessions = CodexSessions;

#[async_trait::async_trait]
impl SessionDriver for CodexSessions {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        transcript(ctx, agent_session_id, cwd).await
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        list_existing(ctx, cwd).await
    }

    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        live::start(ctx, spec).await
    }

    /// Codex does not need the conversation's folder to rename it.
    async fn rename(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        _cwd: &Path,
        title: &str,
    ) -> Result<Renamed, DriverError> {
        rename::rename(ctx, agent_session_id, title).await
    }
}

#[cfg(test)]
mod tests;
