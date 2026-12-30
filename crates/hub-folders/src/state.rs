use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_base::PartEnv;
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_platform::dir_key;
use tokio::sync::Semaphore;

use crate::changes::{self, Changes};
use crate::diff::{self, Asked, Diff};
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
}

impl FoldersState {
    pub(crate) fn new(env: &PartEnv, folders: Arc<Folders>, hooks: &Hooks) -> FoldersState {
        FoldersState {
            folders,
            limits: hooks.limits(),
            log: env.log.clone(),
            reads: Arc::new(Semaphore::new(READS_AT_ONCE)),
            changes: Turns::new(),
        }
    }

    pub(crate) async fn stop(&self) {
        self.changes.stop().await;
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
        let Place { root } = deadline.hold(self.folders.place_of(&cwd)).await??;
        changes::read(&self.reader(root, deadline)?).await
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
