//! Codex's existing conversations, through short-lived `codex app-server`s (ADR-31-3): the list
//! comes from `thread/list`, a conversation's content from Codex's own record of it, whose path
//! `thread/read` gives (ADR-31-2: `thread/read`'s turns have no commands and no reasoning).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::server::ShortLived;
use super::{Codex, live, rename, rollout};
use crate::session::{
    AgentCtx, DriverError, ExistingSession, LiveSession, Renamed, SessionDriver, StartSpec,
    Transcript, valid_session_id,
};

/// The sources of the conversations listed: everything but subagents' (`subAgent…`), which
/// Codex leaves out itself when they are not asked for (PRD decision 3).
const SOURCE_KINDS: [&str; 5] = ["cli", "vscode", "exec", "appServer", "unknown"];
/// How many conversations one `thread/list` asks for.
const PAGE_SIZE: u64 = 100;
/// What Codex puts before the path of a conversation it has not loaded.
const VERBATIM_PREFIX: &str = r"\\?\";
/// The folder of an account's folder that holds the records.
const SESSIONS_DIR: &str = "sessions";

/// What a folder is compared by: its normalized spelling's key. `None` when it is not an
/// absolute path.
fn dir_key_of(raw: &str, home: &Path) -> Option<String> {
    hub_platform::normalize_dir(raw, home)
        .ok()
        .map(|normalized| hub_platform::dir_key(&normalized))
}

/// Every page of `thread/list` for `cwd`.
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
        // A cursor that does not move would ask for the same page for ever.
        match next {
            Some(next) if cursor.as_deref() != Some(next) => cursor = Some(next.to_string()),
            _ => return Ok(threads),
        }
    }
}

/// A conversation's title and whether the user gave it: Codex never names a conversation
/// itself, so a `name` is the user's (typed in a terminal or given in the Hub); without one, the
/// `preview` (its first message). `None` when it has neither.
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
        .or_else(|| text("preview").map(|preview| (preview, false)))
}

/// A conversation's last change in unix seconds; `None` when it is not an integer.
fn updated_at_of(thread: &Value) -> Option<i64> {
    thread.get("updatedAt").and_then(Value::as_i64)
}

/// The conversations Codex lists for exactly `cwd`, in the order Codex gives them. Codex
/// already filters by folder (case and separators aside); each is compared again here the way
/// every folder in the Hub is.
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

/// `thread.path` as Codex gave it → the record to read: without a leading `\\?\`, and only
/// when it lies under `<account folder>/sessions/`. Anything else is HistoryMissing.
pub(super) fn record_path(ctx: AgentCtx<'_>, raw: &str) -> Result<PathBuf, DriverError> {
    let home = &ctx.env.home;
    let raw = raw.strip_prefix(VERBATIM_PREFIX).unwrap_or(raw);
    let path = hub_platform::normalize_dir(raw, home).map_err(|_| DriverError::HistoryMissing)?;
    let sessions = crate::dir_path(&Codex, home, ctx.dir).join(SESSIONS_DIR);
    let sessions =
        dir_key_of(&sessions.to_string_lossy(), home).ok_or(DriverError::HistoryMissing)?;
    let inside = hub_platform::dir_key(&path)
        .strip_prefix(&sessions)
        .is_some_and(|rest| rest.starts_with(['\\', '/']));
    if inside {
        Ok(path)
    } else {
        Err(DriverError::HistoryMissing)
    }
}

/// A conversation's content, title and last change: `thread/read` for its record's path, then
/// the record itself.
async fn history(ctx: AgentCtx<'_>, id: &str, cwd: &Path) -> Result<Transcript, DriverError> {
    if !valid_session_id(id) {
        return Err(DriverError::HistoryMissing);
    }
    let mut codex = ShortLived::start(ctx).await?;
    let read = codex
        .call(
            "thread/read",
            json!({"threadId": id, "includeTurns": false}),
        )
        .await;
    codex.end().await;
    let result = match read {
        Ok(result) => result,
        // Codex refuses a conversation it does not know.
        Err(DriverError::Rejected(_)) => return Err(DriverError::HistoryMissing),
        Err(e) => return Err(e),
    };
    let thread = result.get("thread").ok_or(DriverError::HistoryMissing)?;
    let raw = thread
        .get("path")
        .and_then(Value::as_str)
        .ok_or(DriverError::HistoryMissing)?;
    let record = record_path(ctx, raw)?;
    let cwd = cwd.to_path_buf();
    // The record may be several MB.
    let items = tokio::task::spawn_blocking(move || rollout::read(&record, &cwd))
        .await
        .map_err(|e| {
            DriverError::Protocol(format!("reading the conversation's record failed: {e}"))
        })??;
    let title = title_of(thread);
    Ok(Transcript {
        items,
        title_by_user: title.as_ref().is_some_and(|(_, by_user)| *by_user),
        title: title.map(|(title, _)| title),
        updated_at: updated_at_of(thread),
    })
}

/// Codex's session driver.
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
        history(ctx, agent_session_id, cwd).await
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
