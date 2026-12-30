//! Untrusted: these paths and files come from a repository someone else wrote.

use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use hub_files::manage::{Os, names};

const MAX_TEXT: u64 = 10 * 1024 * 1024;

pub(super) fn is_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && names::check(Os::Windows, name).is_ok()
}

/// `None` when it leads out of the folder or could on some OS (`C:x`, `a\..\..`).
pub(super) fn relative(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ if names::check(Os::Windows, part).is_ok() => parts.push(part),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

#[derive(Debug)]
pub(super) struct Folder {
    path: PathBuf,
    real: PathBuf,
}

impl Folder {
    pub(super) fn open(path: &Path) -> io::Result<Folder> {
        let real = fs::canonicalize(path)?;
        if !fs::metadata(&real)?.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(Folder {
            path: path.to_path_buf(),
            real,
        })
    }

    pub(super) fn find(&self, rel: &str) -> Result<Option<PathBuf>, String> {
        let path = self.path.join(rel);
        match fs::canonicalize(&path) {
            Ok(real) if real.starts_with(&self.real) => Ok(Some(real)),
            Ok(_) => Err(format!("{rel} is a link to outside the folder")),
            Err(e) if is_missing(&e) => match fs::symlink_metadata(&path) {
                Ok(_) => Err(format!("{rel} is a link to nothing")),
                Err(_) => Ok(None),
            },
            Err(e) => Err(format!("cannot read {rel}: {e}")),
        }
    }

    pub(super) fn text(&self, rel: &str) -> Result<Option<String>, String> {
        let Some(real) = self.find(rel)? else {
            return Ok(None);
        };
        let failed = |e: io::Error| format!("cannot read {rel}: {e}");
        if !fs::metadata(&real).map_err(failed)?.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        fs::File::open(&real)
            .and_then(|file| file.take(MAX_TEXT + 1).read_to_end(&mut bytes))
            .map_err(failed)?;
        if bytes.len() as u64 > MAX_TEXT {
            return Err(format!("{rel} is too large"));
        }
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    pub(super) fn folders_in(&self, rel: &str) -> Result<Vec<String>, String> {
        let Some(real) = self.find(rel)? else {
            return Ok(Vec::new());
        };
        if !real.is_dir() {
            return Ok(Vec::new());
        }
        let failed = |e: io::Error| format!("cannot read {rel}: {e}");
        let mut found = Vec::new();
        for entry in fs::read_dir(&real).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            if entry.path().is_dir()
                && let Some(name) = entry.file_name().to_str()
            {
                found.push(name.to_string());
            }
        }
        found.sort();
        Ok(found)
    }

    /// Windows finds `rel` in any case.
    pub(super) fn on_disk(&self, rel: &str) -> Result<String, String> {
        let mut found: Vec<String> = Vec::new();
        for part in rel.split('/').filter(|part| !part.is_empty()) {
            let above = found.join("/");
            let names = self.folders_in(&above)?;
            let name = names
                .iter()
                .find(|name| *name == part)
                .or_else(|| names.iter().find(|name| same_name(name, part)));
            found.push(name.map_or(part, String::as_str).to_string());
        }
        Ok(found.join("/"))
    }

    pub(super) fn real(&self) -> &Path {
        &self.real
    }
}

pub(super) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A file in the middle of a path is `NotADirectory`.
fn is_missing(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

#[cfg(test)]
pub(crate) mod tests;
