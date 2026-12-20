//! Which incoming items clash with what is already at the destination (I5). A folder meeting a
//! folder merges; every other meeting is one conflict, and nothing under it is compared.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::ApiError;
use crate::files::list::Kind;

/// One item to be put at the destination, by its path under it (`/` between parts).
#[derive(Debug, Clone, PartialEq, Eq)]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) struct Incoming {
    pub rel: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) struct Conflict {
    pub rel: String,
    pub existing: Kind,
    pub incoming: Kind,
}

/// What is at `path`: `None` when nothing is, or it cannot be read (the work on it fails later,
/// item by item). A link to a folder is a folder, as the file panel shows it; anything else
/// (a broken link, a FIFO) is a file.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) fn existing_kind(path: &Path) -> Option<Kind> {
    fs::symlink_metadata(path).ok()?;
    if fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        Some(Kind::Dir)
    } else {
        Some(Kind::File)
    }
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
fn under(dest: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(dest.to_path_buf(), |p, part| p.join(part))
}

/// The conflicts between `items` and what is in `dest`, each `rel` once, in the order first
/// met. Every folder above an item counts as an incoming folder even when `items` leaves it
/// out: an upload lists only files and empty folders, and its folder can still meet a file.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) fn find(dest: &Path, items: &[Incoming]) -> Vec<Conflict> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut ordered: Vec<(&str, Kind)> = Vec::new();
    for item in items {
        let kind = if item.is_dir { Kind::Dir } else { Kind::File };
        let above = item
            .rel
            .match_indices('/')
            .map(|(at, _)| (&item.rel[..at], Kind::Dir));
        for (rel, kind) in above.chain([(item.rel.as_str(), kind)]) {
            if seen.insert(rel) {
                ordered.push((rel, kind));
            }
        }
    }
    // Paths not compared further: nothing there, or a conflict that takes all under it along.
    let mut stopped: HashSet<&str> = HashSet::new();
    let mut found = Vec::new();
    for (rel, incoming) in ordered {
        let above_stopped = rel
            .match_indices('/')
            .any(|(at, _)| stopped.contains(&rel[..at]));
        if above_stopped {
            continue;
        }
        match existing_kind(&under(dest, rel)) {
            None => {
                stopped.insert(rel);
            }
            Some(Kind::Dir) if incoming == Kind::Dir => {}
            Some(existing) => {
                stopped.insert(rel);
                found.push(Conflict {
                    rel: rel.to_string(),
                    existing,
                    incoming,
                });
            }
        }
    }
    found
}

/// What the user chose for one conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) enum Answer {
    Replace,
    Keep,
    Skip,
}

/// `{"<rel>": "replace" | "keep" | "skip"}`. A conflict left out is the caller's to skip.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) fn parse_answers(v: &serde_json::Value) -> Result<HashMap<String, Answer>, ApiError> {
    let bad = || ApiError::bad_request("Answers must map each path to replace, keep or skip.");
    let map = v.as_object().ok_or_else(bad)?;
    map.iter()
        .map(|(rel, answer)| {
            let answer = match answer.as_str() {
                Some("replace") => Answer::Replace,
                Some("keep") => Answer::Keep,
                Some("skip") => Answer::Skip,
                _ => return Err(bad()),
            };
            Ok((rel.clone(), answer))
        })
        .collect()
}

#[cfg(test)]
mod tests;
