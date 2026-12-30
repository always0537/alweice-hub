use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_base::PartEnv;
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_platform::dir_key;
use tokio::sync::Semaphore;

use crate::changes::{self, Changes};
use crate::compared;
use crate::diff::{self, Asked, Diff};
use crate::fetch::{self, Fetched, LastFetches};
use crate::followed::Place;
use crate::hooks::Limits;
use crate::probe::GIT_NOT_FOUND;
use crate::reader::{Deadline, Reader, Unreadable};
use crate::turns::Turns;
use crate::{Folders, Hooks};

const READS_AT_ONCE: usize = 4;

#[derive(Clone)]
pub struct FoldersState {
    pub(crate) folders: Arc<Folders>,
    limits: Limits,
    log: Log,
    reads: Arc<Semaphore>,
    changes: Arc<Turns<Result<Changes, Unreadable>>>,
    fetches: Arc<Turns<Fetched>>,
    last_fetches: LastFetches,
}

impl FoldersState {
    pub(crate) fn new(env: &PartEnv, folders: Arc<Folders>, hooks: &Hooks) -> FoldersState {
        FoldersState {
            folders,
            limits: hooks.limits(),
            log: env.log.clone(),
            reads: Arc::new(Semaphore::new(READS_AT_ONCE)),
            changes: Turns::new(),
            fetches: Turns::new(),
            last_fetches: LastFetches::new(env.clock.clone()),
        }
    }

    pub(crate) async fn stop(&self) {
        self.changes.stop().await;
        self.fetches.stop().await;
    }

    pub(crate) async fn changes(&self, cwd: &Path) -> Result<Changes, ApiError> {
        let (state, folder) = (self.clone(), cwd.to_path_buf());
        let work = async move { state.read_changes(folder).await };
        let read = self.changes.join_or_start(&dir_key(cwd), work).await;
        let read = read.ok_or_else(|| internal(&self.log, "read git changes", "it ended early"))?;
        Ok(read?)
    }

    pub(crate) async fn followed_root(&self, root: &str) -> Result<Option<PathBuf>, ApiError> {
        let deadline = Deadline::after(self.limits.time);
        Ok(deadline.hold(self.folders.followed_root(root)).await?)
    }

    pub(crate) async fn diff(&self, root: PathBuf, asked: &Asked) -> Result<Diff, ApiError> {
        let _turn = self.reads.acquire().await;
        let deadline = Deadline::after(self.limits.time);
        Ok(diff::read(&self.reader(root, deadline)?, asked).await?)
    }

    async fn read_changes(&self, cwd: PathBuf) -> Result<Changes, Unreadable> {
        let _turn = self.reads.acquire().await;
        let deadline = Deadline::after(self.limits.time);
        let Place { root, repo } = deadline.hold(self.folders.place_of(&cwd)).await??;
        let problem_of = |remote: &str| {
            let last_fetch = self.last_fetches.of(&fetch::key_of(&repo, remote));
            last_fetch.and_then(|fetched| fetched.problem())
        };
        changes::read(&self.reader(root, deadline)?, problem_of).await
    }

    pub(crate) async fn fetch(&self, cwd: &Path) -> Result<Option<String>, ApiError> {
        let deadline = Deadline::after(self.limits.time);
        let Place { root, repo } = deadline.hold(self.folders.place_of(cwd)).await??;
        let git = self.reader(root, deadline)?;
        let Some(remote) = compared::remote(&git).await? else {
            return Ok(None);
        };
        let key = fetch::key_of(&repo, &remote);
        let (state, of_remote) = (self.clone(), key.clone());
        let work = async move { state.fetch_unless_recent(&git, &remote, &of_remote).await };
        let fetched = self.fetches.join_or_start(&key, work).await;
        let fetched =
            fetched.ok_or_else(|| internal(&self.log, "fetch from a remote", "it ended early"))?;
        Ok(fetched.problem())
    }

    async fn fetch_unless_recent(&self, git: &Reader, remote: &str, key: &str) -> Fetched {
        if let Some(fetched) = self.last_fetches.recent(key) {
            return fetched;
        }
        let fetched = fetch::fetch(git, remote, self.limits.fetch).await;
        self.last_fetches.keep(key, fetched.clone());
        fetched
    }

    fn reader(&self, root: PathBuf, deadline: Deadline) -> Result<Reader, Unreadable> {
        let git = self.folders.git();
        let git = git.ok_or_else(|| Unreadable(GIT_NOT_FOUND.to_string()))?;
        Ok(Reader {
            git: git.to_path_buf(),
            root,
            deadline,
            output_limit: self.limits.output,
        })
    }
}
