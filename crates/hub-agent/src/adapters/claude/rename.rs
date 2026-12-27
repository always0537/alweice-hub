//! Renaming a Claude session that is not running: a `custom-title` line appended to its file,
//! the same line Claude Code writes for `/rename`, which both Claude Code and the Hub read as
//! the user's own name (the last one wins).

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use hub_agent_base::session::{DriverError, Renamed};
use serde::Serialize;

use super::paths::find_session;

/// The line, with its keys in the order Claude Code writes them (a derived `Serialize` keeps
/// the field order; `serde_json` objects here are sorted by key).
#[derive(Serialize)]
struct CustomTitle<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "customTitle")]
    custom_title: &'a str,
    #[serde(rename = "sessionId")]
    session_id: &'a str,
}

/// A candidate file counts when it is a file and not empty, as for reading it (an empty file
/// is not the session's).
fn non_empty_file(path: PathBuf) -> Option<PathBuf> {
    let meta = fs::metadata(&path).ok()?;
    (meta.is_file() && meta.len() > 0).then_some(path)
}

/// Appends `title` as the session's `custom-title` line to its file, found as for reading it.
/// `Err(HistoryMissing)` when `id` is not a UUID (nothing touched) or there is no such file;
/// `Err(Io)` when it cannot be written. Only appends, never creates a file.
///
/// The SDK's `rename_session` (claude-agent-sdk 0.2.193 `_internal/session_mutations.py`)
/// appends the same line. This one is the Hub's own, not a copy of it, and differs on purpose:
/// - When the file does not end with a line break, one is written first. Without it the new
///   line would join the last one, and neither could be read.
/// - The file is found as the Hub reads it ([`find_session`]: the project folder of `cwd`,
///   then every `projects/*/` folder; no git worktrees), where the SDK, given a folder, tries
///   its worktrees and never every folder. The name must go into the file the Hub reads its
///   title from, or the Hub would not see the name it wrote.
/// - `title` is written as it is: not stripped, and an empty one is not refused. The core has
///   already normalized it and never sends an empty one.
/// - Characters other than ASCII are written as they are, where Python's `json.dumps` escapes
///   them as `\uXXXX`; both read back the same.
/// - An id that is not a UUID is `HistoryMissing`, as for reading, where the SDK raises
///   `ValueError`.
pub(super) fn rename_session(
    account: &Path,
    cwd: &Path,
    id: &str,
    title: &str,
) -> Result<Renamed, DriverError> {
    let path = find_session(account, cwd, id, non_empty_file).ok_or(DriverError::HistoryMissing)?;
    append_title(&path, id, title).map_err(|e| DriverError::Io(e.to_string()))?;
    Ok(Renamed::Done)
}

/// One `write_all` of the whole line (and the line break before it, when needed): a write cut
/// short leaves at most one unreadable last line, which readers of the file skip.
fn append_title(path: &Path, id: &str, title: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).append(true).open(path)?;
    let mut buf = Vec::new();
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0u8; 1];
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            buf.push(b'\n');
        }
    }
    let line = CustomTitle {
        kind: "custom-title",
        custom_title: title,
        session_id: id,
    };
    serde_json::to_writer(&mut buf, &line).map_err(io::Error::other)?;
    buf.push(b'\n');
    // In append mode every write goes to the end, whatever the seek above did.
    file.write_all(&buf)
}
