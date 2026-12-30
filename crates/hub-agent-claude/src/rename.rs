//! The `custom-title` line is the one Claude Code writes for `/rename`; the last one wins.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use hub_agent_base::session::{DriverError, Renamed};
use serde::Serialize;

use super::paths::find_session;

/// The keys are in the order Claude Code writes them; `serde_json` objects are sorted by key.
#[derive(Serialize)]
struct CustomTitle<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "customTitle")]
    custom_title: &'a str,
    #[serde(rename = "sessionId")]
    session_id: &'a str,
}

fn non_empty_file(path: PathBuf) -> Option<PathBuf> {
    let meta = fs::metadata(&path).ok()?;
    (meta.is_file() && meta.len() > 0).then_some(path)
}

/// The SDK's `rename_session` (claude-agent-sdk 0.2.193 `_internal/session_mutations.py`) appends
/// the same line. Differences, on purpose:
/// - When the file does not end with a line break, one is written first: the new line would join
///   the last one, and neither could be read.
/// - The file is found as the Hub reads it, where the SDK tries the folder's worktrees and never
///   every folder: the Hub would not see a name written to another file.
/// - `title` is neither stripped nor refused when empty: the core has already normalized it.
/// - Characters other than ASCII are written as they are, where Python's `json.dumps` escapes them;
///   both read back the same.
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

/// One `write_all`: a write cut short leaves at most one unreadable last line, which readers skip.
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
