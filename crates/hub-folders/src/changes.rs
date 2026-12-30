use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::Serialize;

use crate::compared::{self, Unpushed};
use crate::counted::{self, AllCounted, Lines};
use crate::reader::{Reader, Unreadable};
use crate::status::{self, Change, Status};
use crate::untracked::{self, Untracked};

const LISTED: usize = 500;

const SHORT_COMMIT: usize = 7;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Changes {
    root: String,
    branch: Option<String>,
    head: Option<String>,
    target: Option<String>,
    ahead: Option<u64>,
    behind: Option<u64>,
    fetch_problem: Option<String>,
    uncommitted: Listed,
    committed: Option<Listed>,
}

#[derive(Debug, Clone, Serialize)]
struct Listed {
    files: Vec<ChangedFile>,
    more: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ChangedFile {
    pub(crate) path: String,
    pub(crate) from: Option<String>,
    pub(crate) status: Change,
    pub(crate) added: Option<u64>,
    pub(crate) removed: Option<u64>,
    #[serde(skip)]
    pub(crate) kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Tracked,
    Untracked,
    OtherRepo,
}

pub(crate) struct Group {
    pub(crate) files: Vec<ChangedFile>,
    pub(crate) is_cut: bool,
}

pub(crate) async fn read(
    git: &Reader,
    fetch_problem_of: impl Fn(&str) -> Option<String>,
) -> Result<Changes, Unreadable> {
    let status = status::read(git).await?;
    let compared = compared::read(git, status.branch.as_deref()).await?;
    let Unpushed { ahead, behind } = compared.unpushed(git, &status).await?;
    let mut committed = None;
    if let Some(head) = &status.head
        && let Some(base) = compared.base_of(git, head).await?
    {
        let group = committed_since(git, &base, head).await?;
        committed = Some(listed(git, group).await?);
    }
    let base = base_of_uncommitted(git, &status).await?;
    let uncommitted = uncommitted(git, &status, &base).await?;
    Ok(Changes {
        root: git.root.to_string_lossy().into_owned(),
        head: status.head.map(|head| head[..SHORT_COMMIT].to_string()),
        branch: status.branch,
        target: compared.target,
        ahead,
        behind,
        fetch_problem: compared.remote.as_deref().and_then(fetch_problem_of),
        uncommitted: listed(git, uncommitted).await?,
        committed,
    })
}

pub(crate) async fn base_of_uncommitted(
    git: &Reader,
    status: &Status,
) -> Result<String, Unreadable> {
    match &status.head {
        Some(head) => Ok(head.clone()),
        None => {
            let empty_tree = ["hash-object", "-t", "tree", "--stdin"];
            git.read_text(&empty_tree).await
        }
    }
}

pub(crate) async fn uncommitted(
    git: &Reader,
    status: &Status,
    base: &str,
) -> Result<Group, Unreadable> {
    let counted = counted::read(git, &[base]).await?;
    Ok(Group {
        is_cut: status.is_cut || counted.is_cut,
        files: joined(status, &counted),
    })
}

pub(crate) async fn committed_since(
    git: &Reader,
    base: &str,
    head: &str,
) -> Result<Group, Unreadable> {
    let counted = counted::read(git, &[base, head]).await?;
    let files = counted.files.into_iter().map(|file| ChangedFile {
        path: file.path,
        from: file.from,
        status: file.change,
        added: file.lines.added,
        removed: file.lines.removed,
        kind: kind_of(file.is_submodule),
    });
    Ok(Group {
        files: files.collect(),
        is_cut: counted.is_cut,
    })
}

fn kind_of(is_submodule: bool) -> Kind {
    if is_submodule {
        Kind::OtherRepo
    } else {
        Kind::Tracked
    }
}

fn joined(status: &Status, counted: &AllCounted) -> Vec<ChangedFile> {
    let by_path: HashMap<&str, _> = counted.files.iter().map(|c| (&*c.path, c)).collect();
    let sum = |a: Option<u64>, b: Option<u64>| Some(a? + b?);
    let mut files = Vec::new();
    for tracked in &status.tracked {
        let old = tracked.from.as_deref();
        let left_behind = old.and_then(|old| by_path.get(old));
        let file = |path: &str, from: Option<&String>, status, lines: Lines, kind| ChangedFile {
            path: path.to_string(),
            from: from.cloned(),
            status,
            added: lines.added,
            removed: lines.removed,
            kind,
        };
        let found = match (by_path.get(&*tracked.path), left_behind) {
            (Some(new), _) if new.from.is_some() => file(
                &new.path,
                new.from.as_ref(),
                Change::Renamed,
                new.lines,
                kind_of(new.is_submodule),
            ),
            (Some(new), Some(left)) => {
                let lines = Lines {
                    added: sum(new.lines.added, left.lines.added),
                    removed: sum(new.lines.removed, left.lines.removed),
                };
                let kind = kind_of(new.is_submodule);
                file(
                    &new.path,
                    tracked.from.as_ref(),
                    tracked.change,
                    lines,
                    kind,
                )
            }
            (Some(new), None) if old.is_some() && !counted.is_cut => {
                let kind = kind_of(new.is_submodule);
                file(&new.path, None, Change::Added, new.lines, kind)
            }
            (Some(new), None) => {
                let kind = kind_of(new.is_submodule);
                file(
                    &new.path,
                    tracked.from.as_ref(),
                    tracked.change,
                    new.lines,
                    kind,
                )
            }
            (None, Some(left)) => {
                let kind = kind_of(left.is_submodule);
                file(&left.path, None, Change::Deleted, left.lines, kind)
            }
            (None, None) if counted.is_cut => file(
                &tracked.path,
                tracked.from.as_ref(),
                tracked.change,
                Lines::default(),
                Kind::Tracked,
            ),
            (None, None) if tracked.is_conflicted => {
                let no_lines = Lines {
                    added: Some(0),
                    removed: Some(0),
                };
                file(&tracked.path, None, tracked.change, no_lines, Kind::Tracked)
            }
            (None, None) => continue,
        };
        files.push(found);
    }
    let tracked: HashSet<String> = files.iter().map(|file| file.path.clone()).collect();
    let untracked = status.untracked.iter();
    let untracked = untracked.filter(|path| !tracked.contains(*path));
    files.extend(untracked.map(|path| {
        let other_repo = path.strip_suffix('/');
        ChangedFile {
            path: other_repo.unwrap_or(path).to_string(),
            from: None,
            status: Change::Added,
            added: None,
            removed: None,
            kind: match other_repo {
                Some(_) => Kind::OtherRepo,
                None => Kind::Untracked,
            },
        }
    }));
    files
}

async fn listed(git: &Reader, group: Group) -> Result<Listed, Unreadable> {
    let Group { mut files, is_cut } = group;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let more = files.len().saturating_sub(LISTED);
    files.truncate(LISTED);
    if files.iter().any(|file| file.kind == Kind::Untracked) {
        files = with_lines(git, files).await?;
    }
    Ok(Listed {
        files,
        more: (!is_cut).then_some(more),
    })
}

async fn with_lines(
    git: &Reader,
    mut files: Vec<ChangedFile>,
) -> Result<Vec<ChangedFile>, Unreadable> {
    let (root, deadline): (PathBuf, _) = (git.root.clone(), git.deadline);
    let counting = move || {
        for file in files.iter_mut().filter(|f| f.kind == Kind::Untracked) {
            if deadline.has_passed() {
                return Err(deadline.missed());
            }
            if let Some(Untracked::Text(text)) = untracked::read(&root.join(&file.path)) {
                file.added = Some(untracked::lines(&text).len() as u64);
                file.removed = Some(0);
            }
        }
        Ok(files)
    };
    let counted = deadline.hold(tokio::task::spawn_blocking(counting)).await?;
    counted.map_err(|e| Unreadable(format!("Couldn't count lines: {e}")))?
}
