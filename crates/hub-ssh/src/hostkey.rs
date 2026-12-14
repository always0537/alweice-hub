//! The hub's own `known_hosts` (`<data folder>/ssh/known_hosts`): one line per machine, its
//! host field the machine's alias (`alweice-<ULID>`, given to ssh as `HostKeyAlias`). ssh compares
//! host names without case (and writes them lower-cased), so this does too.

use std::io;
use std::path::{Path, PathBuf};

use crate::SshError;

#[cfg(test)]
mod tests;

pub(crate) fn io_error(what: &str, path: &Path, e: io::Error) -> SshError {
    SshError::Io(format!("{what} {}: {e}", path.display()))
}

/// The host field of a `known_hosts` line (`None` for blank lines and comments).
pub(crate) fn host_of(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    line.split_whitespace().next()
}

/// Compared without case: ssh writes the alias lower-cased.
pub(crate) fn is_for(line: &str, alias: &str) -> bool {
    host_of(line).is_some_and(|host| host.eq_ignore_ascii_case(alias))
}

/// The key type of a `known_hosts` line (`ssh-ed25519`).
pub(crate) fn key_type_of(line: &str) -> Option<&str> {
    line.split_whitespace().nth(1)
}

/// The text of `path`; empty when the file does not exist. A missing folder counts as missing
/// too, but a file where the folder should be is an error.
async fn read_or_empty(path: &Path) -> Result<String, SshError> {
    if let Some(dir) = path.parent()
        && let Ok(meta) = tokio::fs::metadata(dir).await
        && !meta.is_dir()
    {
        return Err(SshError::Io(format!("{} is not a folder", dir.display())));
    }
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(io_error("cannot read", path, e)),
    }
}

/// Replaces `path` with `text`, through a file next to it and a rename, so the file is never
/// half written.
async fn replace(path: &Path, text: &str) -> Result<(), SshError> {
    let tmp: PathBuf = path.with_extension(format!("tmp-{}", ulid::Ulid::new()));
    if let Err(e) = tokio::fs::write(&tmp, text).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(io_error("cannot write", &tmp, e));
    }
    if let Err(e) = tokio::fs::rename(&tmp, path).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(io_error("cannot replace", path, e));
    }
    Ok(())
}

/// `text` without the lines whose host field is `alias`.
fn without(text: &str, alias: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if !is_for(line, alias) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Puts `line` (whose host field is `alias`) in the file, instead of any earlier line for the
/// alias.
pub(crate) async fn add(path: &Path, alias: &str, line: &str) -> Result<(), SshError> {
    if !is_for(line, alias) {
        return Err(SshError::Io(format!(
            "the host key line is not for {alias}"
        )));
    }
    let mut text = without(&read_or_empty(path).await?, alias);
    text.push_str(line.trim());
    text.push('\n');
    replace(path, &text).await
}

/// Takes the lines for `alias` out of the file; none there (or no file) is not an error.
pub(crate) async fn remove(path: &Path, alias: &str) -> Result<(), SshError> {
    let text = read_or_empty(path).await?;
    if !text.lines().any(|line| is_for(line, alias)) {
        return Ok(());
    }
    replace(path, &without(&text, alias)).await
}

/// The first line of a `known_hosts` file `probe` let ssh write; `None` when there is none.
pub(crate) async fn first_line(path: &Path) -> Result<Option<String>, SshError> {
    let text = read_or_empty(path).await?;
    Ok(text
        .lines()
        .find(|line| host_of(line).is_some())
        .map(|line| line.trim().to_string()))
}
