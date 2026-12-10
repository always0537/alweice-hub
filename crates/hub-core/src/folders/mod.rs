//! What git says about each session's working folder: which repo, the main checkout or a
//! worktree, the folder under its root, the branch (or the commit when detached).

// Nothing calls the probe yet; the tracking that does comes with the session view.
#![allow(dead_code)]

use serde::Serialize;

pub(crate) mod db;
pub(crate) mod probe;

/// A working folder as the sessions show it. JSON:
/// `{"key":"d:\\work\\wt","kind":"worktree","repo":{"key":"d:\\work\\repo\\.git","name":"repo",
/// "root":"D:\\work\\repo"},"subpath":null,"branch":"feat","head":null,"gitError":null,
/// "missing":false}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    /// `dir_key` of the working folder.
    pub key: String,
    /// The last kind known.
    pub kind: FolderKind,
    /// The repo, for `main` and `worktree`.
    pub repo: Option<RepoView>,
    /// Where the folder is under its work tree's root, `/`-separated (`web`); `None` at the root.
    pub subpath: Option<String>,
    /// The current branch's short name; `None` when detached.
    pub branch: Option<String>,
    /// The commit when detached (7 characters or more); `None` otherwise.
    pub head: Option<String>,
    /// Why git could not be read the last time it was asked; `kind`, `repo`, `subpath`,
    /// `branch` and `head` are then the last known.
    pub git_error: Option<String>,
    /// The folder is not a folder now.
    pub missing: bool,
}

/// What a working folder is. JSON: `"main"`, `"worktree"`, `"plain"`, `"unknown"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    /// A repo's main checkout (or a folder under it).
    Main,
    /// A linked worktree (or a folder under it).
    Worktree,
    /// Not in any repo.
    Plain,
    /// Never told apart: not looked at yet, or git could not be read from the start.
    Unknown,
}

/// The repo a working folder belongs to. JSON: `{"key":"…","name":"repo","root":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoView {
    /// `dir_key` of the repo's common git folder: the same for its main checkout and its
    /// worktrees, different for each submodule.
    pub key: String,
    /// The folder name of the main checkout (a bare repo's without `.git`).
    pub name: String,
    /// The main checkout (a bare repo's own folder), normalized.
    pub root: String,
}
/// The part of a [`FolderView`] kept in the `folders` table: the last known kind, repo and
/// branch. Why git could not be read and whether the folder is missing are looked at again
/// after each start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Known {
    pub kind: FolderKind,
    pub repo: Option<RepoView>,
    pub subpath: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
}

impl Known {
    fn of(view: &FolderView) -> Known {
        Known {
            kind: view.kind,
            repo: view.repo.clone(),
            subpath: view.subpath.clone(),
            branch: view.branch.clone(),
            head: view.head.clone(),
        }
    }

    fn view(&self, key: &str) -> FolderView {
        FolderView {
            key: key.to_string(),
            kind: self.kind,
            repo: self.repo.clone(),
            subpath: self.subpath.clone(),
            branch: self.branch.clone(),
            head: self.head.clone(),
            git_error: None,
            missing: false,
        }
    }

    fn unknown() -> Known {
        Known {
            kind: FolderKind::Unknown,
            repo: None,
            subpath: None,
            branch: None,
            head: None,
        }
    }
}

#[cfg(test)]
mod tests;
