//! Paths and files that come from a repository someone else wrote.

use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::files::manage::{Os, names};

/// The longest file read whole. The real ones are far below it.
const MAX_TEXT: u64 = 10 * 1024 * 1024;

/// Whether `name` can name a marketplace or a plugin: it becomes a folder's name on every OS.
pub(super) fn is_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && names::check(Os::Windows, name).is_ok()
}

/// `raw`, a path under some folder, without `.` and `..`; empty for the folder itself. `None`
/// when it leads out of the folder or could mean another place on some OS (`C:x`, `a\..\..`).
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

/// A folder whose files may be read, as long as no link leads out of it.
#[derive(Debug)]
pub(super) struct Folder {
    path: PathBuf,
    /// `path` with every link resolved.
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

    /// The place of `rel` with every link resolved; `None` when nothing is there. An error says
    /// what is wrong with it: a link that leads out of the folder, or nowhere.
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

    /// The text of the file `rel`; `None` when there is no such file. What is not UTF-8 is
    /// replaced.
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

    /// The folders in `rel`, links to folders too, in name order; none when `rel` is no folder.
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

    /// `rel`, which is there, spelled as it is on the disk: Windows finds it in any case.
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

/// Whether two names are one on a file system that ignores case.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A file in the middle of a path is `NotADirectory`.
fn is_missing(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

#[cfg(test)]
pub(crate) mod tests;
