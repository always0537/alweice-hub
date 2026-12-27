//! Where Claude Code keeps a session: `<account folder>/projects/<encoded cwd>/<id>.jsonl`.
//! Ported from the official Claude Agent SDK (Python), which is the only description of the
//! format.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use hub_agent_base::session::valid_session_id;

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py MAX_SANITIZED_LENGTH
pub(super) const MAX_SANITIZED_LENGTH: usize = 200;

const PROJECTS_DIR: &str = "projects";
const SESSION_EXT: &str = ".jsonl";

/// A session file found and read in one go: its content and last change come from the same
/// open file, so nothing can change in between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SessionFile {
    pub path: PathBuf,
    /// The whole file as UTF-8; invalid bytes are replaced (lossy).
    pub content: String,
    /// The file's last change, unix seconds; `None` when it cannot be read.
    pub modified: Option<i64>,
}

/// The 32-bit hash Claude Code adds to a long folder name, in base 36.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _simple_hash
pub(super) fn simple_hash(s: &str) -> String {
    // Python iterates code points; `chars()` does the same. JS `hash |= 0` is a wrapping i32.
    let mut h: i32 = 0;
    for ch in s.chars() {
        h = h.wrapping_shl(5).wrapping_sub(h).wrapping_add(ch as i32);
    }
    // `abs(h)` in Python works on unbounded ints, so i32::MIN becomes 2^31: widen first.
    let mut n = i64::from(h).unsigned_abs();
    if n == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).expect("base-36 digits are ASCII")
}

/// The folder name Claude Code uses for a working folder: every character that is not an ASCII
/// letter or digit becomes `-`; a name longer than 200 characters is cut and gets the hash.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _sanitize_path
pub(super) fn sanitize_path(name: &str) -> String {
    // `_SANITIZE_RE = [^a-zA-Z0-9]`, applied per code point.
    let sanitized: Vec<char> = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    if sanitized.len() <= MAX_SANITIZED_LENGTH {
        return sanitized.into_iter().collect();
    }
    let cut: String = sanitized[..MAX_SANITIZED_LENGTH].iter().collect();
    format!("{cut}-{}", simple_hash(name))
}

/// `path` written as Python's `os.path.realpath` writes it: Rust's `canonicalize` gives
/// Windows paths the verbatim prefix (`\\?\C:\…`, `\\?\UNC\server\…`), which Python's
/// result does not have and which would encode as `----C--…`. Plain string work.
fn strip_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// The working folder as the file system spells it (on Windows that fixes the letter case,
/// which the encoded name and the long-path prefix search compare exactly).
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _canonicalize_path
///
/// Differences, each on purpose:
/// - The SDK then applies NFC normalization; not ported (only macOS file systems hand out
///   decomposed names, and the core does not run there).
/// - Python's non-strict `os.path.realpath` resolves the longest part of the path that exists
///   and keeps the rest as written; `canonicalize` fails on a missing path, so the same is done
///   here by resolving the nearest existing ancestor. When nothing resolves, the string is used
///   as given, as the SDK's `except OSError` branch does.
pub(super) fn canonicalize_path(dir: &Path) -> String {
    let mut existing = dir.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(resolved) = fs::canonicalize(&existing) {
            let mut full = PathBuf::from(strip_verbatim(&resolved.to_string_lossy()));
            for part in rest.iter().rev() {
                full.push(part);
            }
            return full.to_string_lossy().into_owned();
        }
        match (
            existing.file_name().map(|n| n.to_os_string()),
            existing.parent(),
        ) {
            (Some(name), Some(parent)) if !parent.as_os_str().is_empty() => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => return dir.to_string_lossy().into_owned(),
        }
    }
}

fn projects_dir(account: &Path) -> PathBuf {
    account.join(PROJECTS_DIR)
}

/// The project folder of a canonical working folder: the exact encoded name when that folder
/// exists; else, only for names longer than 200 characters, the first folder whose name starts
/// with the cut name and `-` (the hash Claude Code wrote may differ from this one); else
/// `None`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _find_project_dir (the projects
/// folder comes from the account folder given, not `CLAUDE_CONFIG_DIR`: the Hub picks the
/// account itself)
pub(super) fn find_project_dir(account: &Path, canonical_cwd: &str) -> Option<PathBuf> {
    let sanitized = sanitize_path(canonical_cwd);
    let exact = projects_dir(account).join(&sanitized);
    if exact.is_dir() {
        return Some(exact);
    }
    if sanitized.chars().count() <= MAX_SANITIZED_LENGTH {
        return None;
    }
    // The encoded name is ASCII, so cutting by bytes is cutting by characters.
    let prefix = format!("{}-", &sanitized[..MAX_SANITIZED_LENGTH]);
    let entries = fs::read_dir(projects_dir(account)).ok()?;
    entries.filter_map(Result::ok).find_map(|entry| {
        let path = entry.path();
        (path.is_dir() && entry.file_name().to_string_lossy().starts_with(&prefix)).then_some(path)
    })
}

/// Unix seconds of a file's last change.
pub(super) fn modified_secs(meta: &fs::Metadata) -> Option<i64> {
    let modified = meta.modified().ok()?;
    let secs = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok()?,
        Err(e) => -i64::try_from(e.duration().as_secs()).ok()?,
    };
    Some(secs)
}

/// Reads one candidate file. Like the SDK, an empty or unreadable file counts as not there.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _try_read_session_file (the
/// content is decoded lossily instead of failing on invalid UTF-8, and the last change is read
/// from the same open file)
fn try_read(path: PathBuf) -> Option<SessionFile> {
    let mut file = fs::File::open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(SessionFile {
        path,
        content: String::from_utf8_lossy(&bytes).into_owned(),
        modified: modified_secs(&meta),
    })
}

/// Finds `<id>.jsonl` of a session in `cwd`: first in the project folder of `cwd`, then in
/// every other project folder; the first path `try_at` takes wins, with what it gave. `None`
/// when `id` is not a UUID (without touching the file system) or `try_at` takes none. Reading
/// a session and writing its new name both find the file here, so a name written is the one
/// read back.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_file (the search;
/// what makes a candidate count is `try_at`'s)
///
/// Differences, each on purpose:
/// - No git worktree lookup and no `git` run: the Hub shows only the sessions of exactly the
///   folder asked about; a worktree is another folder.
/// - When the project folder does not have it, every `projects/*/` folder is searched (the
///   SDK does that only when no folder is given): encoded names collide and long ones are cut,
///   so a session the user just added is not reported missing.
pub(super) fn find_session<T>(
    account: &Path,
    cwd: &Path,
    id: &str,
    mut try_at: impl FnMut(PathBuf) -> Option<T>,
) -> Option<T> {
    if !valid_session_id(id) {
        return None;
    }
    let file_name = format!("{id}{SESSION_EXT}");
    let canonical = canonicalize_path(cwd);
    let project = find_project_dir(account, &canonical);
    if let Some(dir) = &project
        && let Some(found) = try_at(dir.join(&file_name))
    {
        return Some(found);
    }
    // Same as the SDK's search when no folder is given: every entry of `projects/`, in the
    // order the file system lists them, first file taken wins.
    let entries = fs::read_dir(projects_dir(account)).ok()?;
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|dir| project.as_ref() != Some(dir))
        .find_map(|dir| try_at(dir.join(&file_name)))
}

/// Finds `<id>.jsonl` of a session in `cwd` ([`find_session`]) and reads it: the first
/// non-empty file that can be read. `None` when `id` is not a UUID or there is none.
pub(super) fn read_session_file(account: &Path, cwd: &Path, id: &str) -> Option<SessionFile> {
    find_session(account, cwd, id, try_read)
}
