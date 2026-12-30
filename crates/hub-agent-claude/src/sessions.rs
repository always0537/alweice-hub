use std::fs;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use hub_agent_base::session::{
    AgentCtx, DriverError, ExistingSession, LiveSession, Renamed, SessionDriver, StartSpec,
    Transcript, valid_session_id,
};

use super::Claude;
use super::paths::{canonicalize_path, find_project_dir, modified_secs, read_session_file};
use super::rename::rename_session;
use super::title::{
    LITE_READ_BUF_SIZE, custom_title_of, extract_json_string_field, head_and_tail, read_head,
    title_of,
};
use super::transcript::transcript_items;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ClaudeSessions;

pub(crate) static CLAUDE_SESSIONS: ClaudeSessions = ClaudeSessions;

const SESSION_EXT: &str = ".jsonl";

/// Difference from the SDK, on purpose: it reads `CLAUDE_CONFIG_DIR`; the Hub picks the account
/// itself and passes its folder.
pub(super) fn account_dir(ctx: AgentCtx<'_>) -> PathBuf {
    hub_agent_base::dir_path(&Claude, &ctx.env.home, ctx.dir)
}

struct Lite {
    head: String,
    tail: String,
    modified: Option<i64>,
}

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_lite (the last change
/// in unix seconds, the Hub's unit, instead of milliseconds)
fn read_session_lite(path: &Path) -> Option<Lite> {
    let mut file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    let head = read_head(BufReader::new(&mut file)).ok()?;
    if head.is_empty() {
        return None;
    }
    let tail_offset = size.saturating_sub(LITE_READ_BUF_SIZE as u64);
    file.seek(SeekFrom::Start(tail_offset)).ok()?;
    let mut tail_bytes = Vec::new();
    file.take(LITE_READ_BUF_SIZE as u64)
        .read_to_end(&mut tail_bytes)
        .ok()?;
    let tail = String::from_utf8_lossy(&tail_bytes).into_owned();
    Some(Lite {
        head,
        tail,
        modified: modified_secs(&meta),
    })
}

fn dir_key_of(raw: &str, home: &Path) -> Option<String> {
    hub_platform::normalize_dir(raw, home)
        .ok()
        .map(|normalized| hub_platform::dir_key(&normalized))
}

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _parse_session_info_from_lite
///
/// Difference, on purpose: the first `cwd` in the file must be the folder asked about, as encoded
/// names collide (`a-b` and `a/b` are both `a-b`). Claude Code may have written the folder as asked
/// or its realpath: on Linux `getcwd` returns the path with symbolic links resolved.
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

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _list_sessions_for_project and
/// _read_sessions_from_dir (no sorting, the caller sorts)
///
/// Differences, on purpose:
/// - No git worktree scan (the SDK's `include_worktrees=True`): the Hub lists only the sessions of
///   exactly this folder.
/// - No NFC normalization (see `canonicalize_path`).
/// - The working folder of each file is checked (see `existing_session`).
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

pub(super) fn read_history(
    account: &Path,
    cwd: &Path,
    id: &str,
) -> Result<Transcript, DriverError> {
    let file = read_session_file(account, cwd, id).ok_or(DriverError::HistoryMissing)?;
    let (_, tail) = head_and_tail(file.content.as_bytes());
    let head = read_head(file.content.as_bytes()).unwrap_or_default();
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
