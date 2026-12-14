//! Claude's session driver: the sessions Claude Code already has in a folder, and their
//! content, read from its own files (`<account folder>/projects/<encoded cwd>/<id>.jsonl`)
//! with no `claude` run and no sign-in needed; and live sessions (see `live.rs`).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::Claude;
use super::paths::{canonicalize_path, find_project_dir, modified_secs, read_session_file};
use super::rename::rename_session;
use super::title::{
    LITE_READ_BUF_SIZE, custom_title_of, extract_json_string_field, head_and_tail, title_of,
};
use super::transcript::transcript_items;
use crate::session::{
    AgentCtx, DriverError, ExistingSession, LiveSession, Renamed, SessionDriver, StartSpec,
    Transcript, valid_session_id,
};

/// Reads Claude Code's sessions. Keeps no timer: callers bound each call.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ClaudeSessions;

/// The one driver [`Claude`] returns.
pub(crate) static CLAUDE_SESSIONS: ClaudeSessions = ClaudeSessions;

const SESSION_EXT: &str = ".jsonl";

/// The account's folder: the one asked for, else `~/.claude`.
///
/// Difference from the SDK, on purpose: the SDK reads `CLAUDE_CONFIG_DIR`; the Hub picks the
/// account itself and passes its folder.
pub(super) fn account_dir(ctx: AgentCtx<'_>) -> PathBuf {
    crate::dir_path(&Claude, &ctx.env.home, ctx.dir)
}

/// A session file's head, tail and last change, read without reading the rest.
struct Lite {
    head: String,
    tail: String,
    modified: Option<i64>,
}

/// `None` for an empty or unreadable file.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_lite (the last
/// change in unix seconds, the Hub's unit, instead of milliseconds)
fn read_session_lite(path: &Path) -> Option<Lite> {
    let mut file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    let mut head_bytes = Vec::new();
    (&mut file)
        .take(LITE_READ_BUF_SIZE as u64)
        .read_to_end(&mut head_bytes)
        .ok()?;
    if head_bytes.is_empty() {
        return None;
    }
    let tail_offset = size.saturating_sub(LITE_READ_BUF_SIZE as u64);
    let (head, tail) = if tail_offset == 0 {
        head_and_tail(&head_bytes)
    } else {
        file.seek(SeekFrom::Start(tail_offset)).ok()?;
        let mut tail_bytes = Vec::new();
        file.take(LITE_READ_BUF_SIZE as u64)
            .read_to_end(&mut tail_bytes)
            .ok()?;
        (
            head_and_tail(&head_bytes).0,
            String::from_utf8_lossy(&tail_bytes).into_owned(),
        )
    };
    Some(Lite {
        head,
        tail,
        modified: modified_secs(&meta),
    })
}

/// What `cwd` is compared by: its normalized spelling's key (lower-cased on Windows).
fn dir_key_of(raw: &str, home: &Path) -> Option<String> {
    hub_platform::normalize_dir(raw, home)
        .ok()
        .map(|normalized| hub_platform::dir_key(&normalized))
}

/// One session file of the project folder, when it belongs in the list.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _parse_session_info_from_lite
/// (only what the list shows: sub-agent sessions are skipped, so are sessions with no title,
/// as the SDK skips those with no summary)
///
/// Difference, on purpose: the file's working folder (the first `"cwd":"` in its first
/// 64 KiB) must be the folder asked about, once both are normalized; a file without one is
/// skipped. Encoded names collide (`a-b` and `a/b` are both `a-b`), so the folder name alone
/// does not tell. `cwd_keys` holds the folder as asked and as its realpath: the project folder
/// is found by the realpath, and Claude Code may have written either (on Linux `getcwd`
/// returns the path with symbolic links resolved).
fn existing_session(
    id: &str,
    lite: &Lite,
    cwd_keys: &[String],
    home: &Path,
) -> Option<ExistingSession> {
    let first_line = lite.head.split('\n').next().unwrap_or_default();
    if first_line.contains("\"isSidechain\":true") || first_line.contains("\"isSidechain\": true") {
        return None;
    }
    let file_cwd = extract_json_string_field(&lite.head, "cwd")?;
    if !cwd_keys.contains(&dir_key_of(&file_cwd, home)?) {
        return None;
    }
    let title = title_of(&lite.head, &lite.tail)?;
    Some(ExistingSession {
        agent_session_id: id.to_string(),
        title,
        updated_at: lite.modified,
    })
}

/// The sessions of `cwd` in the account folder, in no order. Folders or files that cannot be
/// read give nothing.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _list_sessions_for_project and
/// _read_sessions_from_dir (only the top level of the project folder is read, so sub-agents'
/// files in `<id>/subagents/` are not; no sorting, the caller sorts)
///
/// Differences, each on purpose:
/// - No git worktree scan and no `git` run (the SDK's `include_worktrees=True`): the Hub lists
///   only the sessions of exactly this folder; a worktree is another folder.
/// - No NFC normalization (see [`canonicalize_path`]).
/// - The working folder of each file is checked (see [`existing_session`]).
fn list_sessions(account: &Path, cwd: &Path, home: &Path) -> Vec<ExistingSession> {
    let raw_cwd = cwd.to_string_lossy();
    let canonical = canonicalize_path(cwd);
    let cwd_keys = [
        dir_key_of(&raw_cwd, home).unwrap_or_else(|| hub_platform::dir_key(cwd)),
        dir_key_of(&canonical, home)
            .unwrap_or_else(|| hub_platform::dir_key(Path::new(&canonical))),
    ];
    let Some(project) = find_project_dir(account, &canonical) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&project) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_suffix(SESSION_EXT)?.to_string();
            if !valid_session_id(&id) {
                return None;
            }
            let lite = read_session_lite(&entry.path())?;
            existing_session(&id, &lite, &cwd_keys, home)
        })
        .collect()
}

/// A session's content, title and last change, all from one read of its file.
pub(super) fn read_history(
    account: &Path,
    cwd: &Path,
    id: &str,
) -> Result<Transcript, DriverError> {
    let file = read_session_file(account, cwd, id).ok_or(DriverError::HistoryMissing)?;
    let (head, tail) = head_and_tail(file.content.as_bytes());
    Ok(Transcript {
        items: transcript_items(&file.content),
        title: title_of(&head, &tail),
        title_by_user: custom_title_of(&head, &tail).is_some(),
        updated_at: file.modified,
    })
}

#[async_trait::async_trait]
impl SessionDriver for ClaudeSessions {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        if !valid_session_id(agent_session_id) {
            return Err(DriverError::HistoryMissing);
        }
        let account = account_dir(ctx);
        let cwd = cwd.to_path_buf();
        let id = agent_session_id.to_string();
        // The file may be several MB.
        tokio::task::spawn_blocking(move || read_history(&account, &cwd, &id))
            .await
            .map_err(|e| DriverError::Protocol(format!("reading the session file failed: {e}")))?
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        let account = account_dir(ctx);
        let home = ctx.env.home.clone();
        let cwd = cwd.to_path_buf();
        tokio::task::spawn_blocking(move || list_sessions(&account, &cwd, &home))
            .await
            .map_err(|e| DriverError::Protocol(format!("reading the session files failed: {e}")))
    }

    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        super::live::start(ctx, spec).await
    }

    /// See [`rename_session`].
    async fn rename(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
        title: &str,
    ) -> Result<Renamed, DriverError> {
        if !valid_session_id(agent_session_id) {
            return Err(DriverError::HistoryMissing);
        }
        let account = account_dir(ctx);
        let cwd = cwd.to_path_buf();
        let id = agent_session_id.to_string();
        let title = title.to_string();
        tokio::task::spawn_blocking(move || rename_session(&account, &cwd, &id, &title))
            .await
            .map_err(|e| DriverError::Protocol(format!("writing the session file failed: {e}")))?
    }
}
