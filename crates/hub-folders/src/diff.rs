use serde::{Deserialize, Serialize};

use crate::changes::{ChangedFile, Kind, base_of_uncommitted, committed_since, uncommitted};
use crate::compared;
use crate::counted::DIFF;
use crate::patch::{self, Row};
use crate::reader::{Reader, Unreadable};
use crate::status::{self, Change};
use crate::untracked::{self, Untracked};

const PATCH_LIMIT: usize = 1024 * 1024;

const ROW_LIMIT: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum GroupName {
    Uncommitted,
    Committed,
}

pub(crate) struct Asked {
    pub(crate) group: GroupName,
    pub(crate) path: String,
    pub(crate) from: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Diff {
    rows: Vec<Row>,
    shown: Shown,
    status: Option<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Shown {
    Text,
    Binary,
    TooLarge,
    NoLines,
    None,
}

impl Diff {
    fn none() -> Diff {
        Diff {
            rows: Vec::new(),
            shown: Shown::None,
            status: None,
        }
    }

    fn without_rows(shown: Shown, status: Change) -> Diff {
        Diff {
            rows: Vec::new(),
            shown,
            status: Some(status),
        }
    }

    fn of(rows: Vec<Row>, status: Change) -> Diff {
        if rows.is_empty() {
            return Diff::without_rows(Shown::NoLines, status);
        }
        if rows.len() > ROW_LIMIT {
            return Diff::without_rows(Shown::TooLarge, status);
        }
        Diff {
            rows,
            shown: Shown::Text,
            status: Some(status),
        }
    }
}

pub(crate) fn is_inside(path: &str) -> bool {
    let has_drive = matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    let mut parts = path.split(['/', '\\']);
    !has_drive && !path.contains('\0') && parts.all(|part| !matches!(part, "" | "." | ".."))
}

pub(crate) async fn read(git: &Reader, asked: &Asked) -> Result<Diff, Unreadable> {
    let names = [Some(&asked.path), asked.from.as_ref()];
    let only: Vec<String> = names
        .into_iter()
        .flatten()
        .map(|name| format!(":(literal){name}"))
        .collect();
    let status = status::read(git, &only).await?;
    let (between, group) = match asked.group {
        GroupName::Uncommitted => {
            let base = base_of_uncommitted(git, &status).await?;
            let group = uncommitted(git, &status, &base, &only).await?;
            (vec![base], group)
        }
        GroupName::Committed => {
            let Some(head) = status.head else {
                return Ok(Diff::none());
            };
            let compared = compared::read(git, status.branch.as_deref()).await?;
            let Some(base) = compared.base_of(git, &head).await? else {
                return Ok(Diff::none());
            };
            let group = committed_since(git, &base, &head, &only).await?;
            (vec![base, head], group)
        }
    };
    let mut files = group.files.into_iter();
    let Some(file) = files.find(|file| file.path == asked.path) else {
        return Ok(Diff::none());
    };
    match file.kind {
        Kind::OtherRepo => Ok(Diff::without_rows(Shown::Binary, file.status)),
        Kind::Untracked => read_untracked(git, file).await,
        Kind::Tracked if file.added.is_none() => Ok(Diff::without_rows(Shown::Binary, file.status)),
        Kind::Tracked => {
            let patch = read_patch(git, &between, &only).await?;
            Ok(match patch {
                Some(patch) => {
                    let rows = patch::rows_of(&patch, &file.path, file.from.as_deref());
                    Diff::of(rows, file.status)
                }
                None => Diff::without_rows(Shown::TooLarge, file.status),
            })
        }
    }
}

async fn read_patch(
    git: &Reader,
    between: &[String],
    only: &[String],
) -> Result<Option<Vec<u8>>, Unreadable> {
    let mut args = vec!["-c", "core.quotePath=false"];
    args.extend(DIFF);
    args.extend([
        "-U3",
        "--inter-hunk-context=0",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    args.extend(between.iter().map(String::as_str));
    args.push("--");
    args.extend(only.iter().map(String::as_str));
    let patch = git.read_up_to(&args, PATCH_LIMIT).await?;
    Ok((!patch.is_cut).then_some(patch.bytes))
}

async fn read_untracked(git: &Reader, file: ChangedFile) -> Result<Diff, Unreadable> {
    let (path, status) = (git.root.join(&file.path), file.status);
    let reading = move || match untracked::read(&path) {
        Some(Untracked::Text(text)) => {
            Diff::of(patch::rows_of_new_file(&untracked::lines(&text)), status)
        }
        Some(Untracked::Binary) => Diff::without_rows(Shown::Binary, status),
        Some(Untracked::TooLarge) => Diff::without_rows(Shown::TooLarge, status),
        None => Diff::none(),
    };
    let read = git.deadline.hold(tokio::task::spawn_blocking(reading));
    let read = read.await?;
    read.map_err(|e| Unreadable(format!("Couldn't read the file: {e}")))
}

#[cfg(test)]
mod tests;
