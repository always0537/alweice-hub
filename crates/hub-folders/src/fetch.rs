use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hub_base::clock::Clock;
use hub_mask::mask;
use tokio::process::Command;

use crate::probe::{KEEP_BYTES, ask_nothing, first_error_line, ssh_is_set};
use crate::reader::{Reader, reading_command};

const AGAIN_AFTER: i64 = 30;

const AGAIN_AFTER_TOO_SLOW: i64 = 30 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fetched {
    Updated,
    Failed(String),
    TooSlow(Duration),
}

impl Fetched {
    pub(crate) fn problem(&self) -> Option<String> {
        match self {
            Fetched::Updated => None,
            Fetched::Failed(why) => Some(mask(why)),
            Fetched::TooSlow(limit) => {
                let secs = limit.as_secs();
                Some(format!("The remote did not answer within {secs} seconds"))
            }
        }
    }

    fn holds_for(&self) -> i64 {
        match self {
            Fetched::Updated | Fetched::Failed(_) => AGAIN_AFTER,
            Fetched::TooSlow(_) => AGAIN_AFTER_TOO_SLOW,
        }
    }
}

pub(crate) fn key_of(repo: &str, remote: &str) -> String {
    format!("{repo}\n{remote}")
}

struct Last {
    at: i64,
    fetched: Fetched,
}

#[derive(Clone)]
pub(crate) struct LastFetches {
    clock: Arc<dyn Clock>,
    by_remote: Arc<Mutex<HashMap<String, Last>>>,
}

impl LastFetches {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> LastFetches {
        LastFetches {
            clock,
            by_remote: Arc::default(),
        }
    }

    pub(crate) fn of(&self, key: &str) -> Option<Fetched> {
        let by_remote = self
            .by_remote
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        by_remote.get(key).map(|last| last.fetched.clone())
    }

    pub(crate) fn recent(&self, key: &str) -> Option<Fetched> {
        let by_remote = self
            .by_remote
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let last = by_remote.get(key)?;
        let age = self.clock.now() - last.at;
        let is_recent = (0..last.fetched.holds_for()).contains(&age);
        is_recent.then(|| last.fetched.clone())
    }

    pub(crate) fn keep(&self, key: &str, fetched: Fetched) {
        let at = self.clock.now();
        let mut by_remote = self
            .by_remote
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        by_remote.insert(key.to_string(), Last { at, fetched });
    }
}

fn command(git: &Path, root: &Path, remote: &str, ssh_is_set: bool) -> Command {
    let branches = format!("+refs/heads/*:refs/remotes/{remote}/*");
    let args = [
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-prune",
        "--no-recurse-submodules",
        "--no-write-fetch-head",
        "--no-auto-maintenance",
        "--refmap=",
        "--",
        remote,
        &branches,
    ];
    let mut cmd = reading_command(git, root, &args);
    ask_nothing(&mut cmd, ssh_is_set);
    cmd
}

pub(crate) async fn fetch(git: &Reader, remote: &str, limit: Duration) -> Fetched {
    let fetching = async {
        let ssh_is_set = ssh_is_set(&git.git, &git.root).await?;
        let cmd = command(&git.git, &git.root, remote, ssh_is_set);
        let done = hub_platform::run_once(cmd, limit, KEEP_BYTES).await;
        done.map_err(|e| format!("Couldn't run git: {e}"))
    };
    match tokio::time::timeout(limit, fetching).await {
        Err(_) => Fetched::TooSlow(limit),
        Ok(Err(why)) => Fetched::Failed(why),
        Ok(Ok(done)) if done.timed_out => Fetched::TooSlow(limit),
        Ok(Ok(done)) if done.code == Some(0) => Fetched::Updated,
        Ok(Ok(done)) => Fetched::Failed(first_error_line(&done)),
    }
}

#[cfg(test)]
mod tests;
