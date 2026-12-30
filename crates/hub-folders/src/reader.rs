use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use hub_base::error::ApiError;
use hub_mask::mask;
use hub_platform::Finished;
use tokio::process::Command;
use tokio::time::Instant;

use crate::probe::{
    KEEP_BYTES, ask_nothing, first_error_line, first_line, git_command, ssh_is_set,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unreadable(pub(crate) String);

impl From<Unreadable> for ApiError {
    fn from(why: Unreadable) -> ApiError {
        ApiError::new(
            StatusCode::FAILED_DEPENDENCY,
            "GIT_UNREADABLE",
            mask(&why.0),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    at: Instant,
    limit: Duration,
}

impl Deadline {
    pub(crate) fn after(limit: Duration) -> Deadline {
        Deadline {
            at: Instant::now() + limit,
            limit,
        }
    }

    pub(crate) fn has_passed(&self) -> bool {
        Instant::now() >= self.at
    }

    pub(crate) fn missed(&self) -> Unreadable {
        let secs = self.limit.as_secs();
        Unreadable(format!("git did not answer within {secs} seconds"))
    }

    pub(crate) async fn hold<T>(&self, work: impl Future<Output = T>) -> Result<T, Unreadable> {
        let done = tokio::time::timeout_at(self.at, work).await;
        done.map_err(|_| self.missed())
    }
}

pub(crate) struct Output {
    pub(crate) bytes: Vec<u8>,
    pub(crate) is_cut: bool,
}

impl Output {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).trim().to_string()
    }

    pub(crate) fn whole_records(&self) -> impl Iterator<Item = String> {
        let records = self.bytes.split_inclusive(|b| *b == 0);
        records
            .filter_map(|record| record.strip_suffix(b"\0"))
            .map(|record| String::from_utf8_lossy(record).into_owned())
    }
}

pub(crate) fn reading_command(git: &Path, root: &Path, ssh_is_set: bool, args: &[&str]) -> Command {
    let settings = [
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        // `git diff` writes the index even with `--no-optional-locks`.
        "-c",
        "diff.autoRefreshIndex=false",
    ];
    let mut cmd = git_command(git, root, &[&settings, args].concat());
    ask_nothing(&mut cmd, ssh_is_set);
    cmd
}

pub(crate) struct Reader {
    pub(crate) git: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) deadline: Deadline,
    output_limit: usize,
    pub(crate) ssh_is_set: bool,
}

impl Reader {
    pub(crate) async fn new(
        git: PathBuf,
        root: PathBuf,
        deadline: Deadline,
        output_limit: usize,
    ) -> Result<Reader, Unreadable> {
        let ssh_is_set = deadline.hold(ssh_is_set(&git, &root)).await?;
        Ok(Reader {
            ssh_is_set: ssh_is_set.map_err(Unreadable)?,
            git,
            root,
            deadline,
            output_limit,
        })
    }

    async fn run(&self, args: &[&str], limit: usize) -> Result<Finished, Unreadable> {
        let cmd = reading_command(&self.git, &self.root, self.ssh_is_set, args);
        let left = self.deadline.at.saturating_duration_since(Instant::now());
        let done = hub_platform::run_once(cmd, left, limit + 1).await;
        let done = done.map_err(|e| Unreadable(format!("Couldn't run git: {e}")))?;
        if done.timed_out {
            return Err(self.deadline.missed());
        }
        Ok(done)
    }

    pub(crate) async fn read_up_to(
        &self,
        args: &[&str],
        limit: usize,
    ) -> Result<Output, Unreadable> {
        let done = self.run(args, limit).await?;
        if done.code != Some(0) {
            return Err(Unreadable(first_error_line(&done)));
        }
        Ok(Output {
            is_cut: done.stdout.len() > limit,
            bytes: done.stdout,
        })
    }

    pub(crate) async fn read(&self, args: &[&str]) -> Result<Output, Unreadable> {
        self.read_up_to(args, self.output_limit).await
    }

    pub(crate) async fn read_text(&self, args: &[&str]) -> Result<String, Unreadable> {
        Ok(self.read_up_to(args, KEEP_BYTES).await?.text())
    }

    pub(crate) async fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, Unreadable> {
        let done = self.run(&["merge-base", a, b], KEEP_BYTES).await?;
        match done.code {
            Some(0) => Ok(Some(first_line(&done))),
            Some(1) => Ok(None),
            _ => Err(Unreadable(first_error_line(&done))),
        }
    }
}

#[cfg(test)]
mod tests;
