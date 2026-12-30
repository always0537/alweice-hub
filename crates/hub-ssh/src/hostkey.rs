use std::io;
use std::path::{Path, PathBuf};

use crate::SshError;

#[cfg(test)]
mod tests;

pub(crate) fn io_error(what: &str, path: &Path, e: io::Error) -> SshError {
    SshError::Io(format!("{what} {}: {e}", path.display()))
}

pub(crate) fn host_of(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    line.split_whitespace().next()
}

/// ssh writes the alias lower-cased and compares host names without case.
pub(crate) fn is_for(line: &str, alias: &str) -> bool {
    host_of(line).is_some_and(|host| host.eq_ignore_ascii_case(alias))
}

pub(crate) fn key_type_of(line: &str) -> Option<&str> {
    line.split_whitespace().nth(1)
}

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

pub(crate) async fn remove(path: &Path, alias: &str) -> Result<(), SshError> {
    let text = read_or_empty(path).await?;
    if !text.lines().any(|line| is_for(line, alias)) {
        return Ok(());
    }
    replace(path, &without(&text, alias)).await
}

pub(crate) async fn first_line(path: &Path) -> Result<Option<String>, SshError> {
    let text = read_or_empty(path).await?;
    Ok(text
        .lines()
        .find(|line| host_of(line).is_some())
        .map(|line| line.trim().to_string()))
}
