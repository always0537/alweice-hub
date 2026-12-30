use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use hub_base::error::ApiError;
use serde::Serialize;

use crate::list::Kind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Incoming {
    pub rel: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conflict {
    pub rel: String,
    pub existing: Kind,
    pub incoming: Kind,
}

pub(crate) fn existing_kind(path: &Path) -> Option<Kind> {
    fs::symlink_metadata(path).ok()?;
    if fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        Some(Kind::Dir)
    } else {
        Some(Kind::File)
    }
}

fn under(dest: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(dest.to_path_buf(), |p, part| p.join(part))
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Replace,
    Keep,
    Skip,
}

pub fn parse_answers(v: &serde_json::Value) -> Result<HashMap<String, Answer>, ApiError> {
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
