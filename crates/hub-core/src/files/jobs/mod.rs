//! Copying and moving items on this machine in the background (PRD-38 C3, I12). A paste runs
//! as a job of the core, not of the request that started it: it goes on when the web app is
//! closed, and any signed-in browser sees it in the list. Jobs are kept in memory only; a core
//! that restarts forgets them (a file being written then leaves only its hidden part file).

pub(crate) mod api;
mod run;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::manage::conflicts::{Answer, Conflict};
use super::manage::errors::ItemError;
use super::manage::protect::Protected;
use super::roots;
use super::trash::events::Publish;
use super::trash::{Trash, Volumes};
use crate::clock::Clock;

pub(crate) use run::{FileOpener, Opener};

pub(crate) const JOB_EVENT: &str = "files.job";

/// How many finished jobs the list keeps; the oldest finished go first.
pub(crate) const KEEP_FINISHED: usize = 50;

/// What gives the protected paths as they are when a job checks its sources.
pub(crate) type MakeProtected =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Protected, String>> + Send>> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Copy,
    Move,
}

impl Op {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Op::Copy => "copy",
            Op::Move => "move",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobState {
    Checking,
    Asking,
    Running,
    Done,
    Cancelled,
}

impl JobState {
    fn as_str(self) -> &'static str {
        match self {
            JobState::Checking => "checking",
            JobState::Asking => "asking",
            JobState::Running => "running",
            JobState::Done => "done",
            JobState::Cancelled => "cancelled",
        }
    }

    pub(crate) fn finished(self) -> bool {
        matches!(self, JobState::Done | JobState::Cancelled)
    }
}

/// One job as the web app sees it.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub id: String,
    pub op: Op,
    pub dest: PathBuf,
    pub state: JobState,
    pub conflicts: Vec<Conflict>,
    /// Progress: what was dealt with, skipped and failed included.
    pub done: u64,
    /// What was put at the destination (detail 39); a move's item counts once its source is gone.
    pub ok: u64,
    pub total: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub current: Option<String>,
    /// What went wrong, item by item, by the path under `dest`.
    pub results: Vec<(String, ItemError)>,
    /// When it started, in unix milliseconds.
    pub at: i64,
}

impl Job {
    pub(crate) fn to_json(&self) -> Value {
        let results: Vec<Value> = self
            .results
            .iter()
            .map(|(rel, e)| json!({"rel": rel, "error": e.to_json()}))
            .collect();
        json!({
            "id": self.id,
            "op": self.op.as_str(),
            "dest": self.dest.to_string_lossy(),
            "state": self.state.as_str(),
            "conflicts": self.conflicts,
            "done": self.done,
            "ok": self.ok,
            "total": self.total,
            "bytes": self.bytes,
            "totalBytes": self.total_bytes,
            "current": self.current,
            "results": results,
            "at": self.at,
        })
    }

    /// Adds what went wrong with `rel`, once: a folder that cannot be read is met both when
    /// the sources are counted and when they are copied.
    fn add_result(&mut self, rel: String, e: ItemError) {
        if !self.results.iter().any(|(r, _)| *r == rel) {
            self.results.push((rel, e));
        }
    }
}

/// A job and what its task and the routes share.
pub(crate) struct Cell {
    job: Mutex<Job>,
    cancel: CancellationToken,
    /// Where the answers go while the job is asking.
    answers: Mutex<Option<oneshot::Sender<HashMap<String, Answer>>>>,
    /// Progress was made since the last event.
    dirty: AtomicBool,
    /// When it finished, as a count of jobs finished before it plus one; 0 while it runs.
    ended: AtomicU64,
}

impl Cell {
    fn lock(&self) -> MutexGuard<'_, Job> {
        self.job.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn snapshot(&self) -> Job {
        self.lock().clone()
    }
}

/// Why an answer, a cancel or a dismiss was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobError {
    NotFound,
    NotAsking,
}

/// The jobs of this core, running and finished.
pub(crate) struct Jobs {
    trash: Arc<Trash>,
    protected: MakeProtected,
    volumes: Arc<dyn Volumes>,
    publish: Publish,
    clock: Arc<dyn Clock>,
    /// For the list of folders made root, which follows a move.
    roots: roots::Deps,
    opener: Arc<dyn Opener>,
    list: Mutex<Vec<Arc<Cell>>>,
    finished: AtomicU64,
    /// How long to wait before each item that is not a folder, so tests can watch a job run.
    #[cfg(feature = "test-hooks")]
    item_delay: std::sync::OnceLock<std::time::Duration>,
    /// Runs once the sources are checked, before anything is put at the destination.
    #[cfg(test)]
    after_checking: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Jobs {
    pub(crate) fn new(
        trash: Arc<Trash>,
        protected: MakeProtected,
        volumes: Arc<dyn Volumes>,
        publish: Publish,
        clock: Arc<dyn Clock>,
        roots: roots::Deps,
    ) -> Arc<Jobs> {
        Arc::new(Jobs::build(
            trash,
            protected,
            volumes,
            publish,
            clock,
            roots,
            Arc::new(FileOpener),
        ))
    }

    fn build(
        trash: Arc<Trash>,
        protected: MakeProtected,
        volumes: Arc<dyn Volumes>,
        publish: Publish,
        clock: Arc<dyn Clock>,
        roots: roots::Deps,
        opener: Arc<dyn Opener>,
    ) -> Jobs {
        Jobs {
            trash,
            protected,
            volumes,
            publish,
            clock,
            roots,
            opener,
            list: Mutex::new(Vec::new()),
            finished: AtomicU64::new(0),
            #[cfg(feature = "test-hooks")]
            item_delay: std::sync::OnceLock::new(),
            #[cfg(test)]
            after_checking: Mutex::new(None),
        }
    }

    /// Waits `delay` before each item that is not a folder (`TestHooks::job_item_delay`).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn with_item_delay(&self, delay: Option<std::time::Duration>) {
        if let Some(delay) = delay {
            let _ = self.item_delay.set(delay);
        }
    }

    fn item_delay(&self) -> Option<std::time::Duration> {
        #[cfg(feature = "test-hooks")]
        return self.item_delay.get().copied();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    fn cells(&self) -> MutexGuard<'_, Vec<Arc<Cell>>> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a job. `sources` and `dest` are normalized and checked by the caller. With
    /// `nothing_to_do` the job is done from the start (every source of a move is in `dest`).
    pub(crate) fn start(
        self: &Arc<Self>,
        op: Op,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        nothing_to_do: bool,
    ) -> Job {
        let job = Job {
            id: ulid::Ulid::new().to_string(),
            op,
            dest: dest.clone(),
            state: if nothing_to_do {
                JobState::Done
            } else {
                JobState::Checking
            },
            conflicts: Vec::new(),
            done: 0,
            ok: 0,
            total: 0,
            bytes: 0,
            total_bytes: 0,
            current: None,
            results: Vec::new(),
            at: self.clock.now().saturating_mul(1000),
        };
        let cell = Arc::new(Cell {
            job: Mutex::new(job.clone()),
            cancel: CancellationToken::new(),
            answers: Mutex::new(None),
            dirty: AtomicBool::new(false),
            ended: AtomicU64::new(0),
        });
        self.cells().push(cell.clone());
        self.publish_job(&job);
        if nothing_to_do {
            self.ended(&cell);
        } else {
            let jobs = self.clone();
            tokio::spawn(async move { run::run(jobs, cell, sources, dest).await });
        }
        job
    }

    fn find(&self, id: &str) -> Option<Arc<Cell>> {
        self.cells().iter().find(|c| c.lock().id == id).cloned()
    }

    /// Every job, in the order they started.
    pub(crate) fn list(&self) -> Vec<Job> {
        let cells: Vec<Arc<Cell>> = self.cells().clone();
        cells.iter().map(|c| c.snapshot()).collect()
    }

    #[cfg(test)]
    pub(crate) fn get(&self, id: &str) -> Option<Job> {
        self.find(id).map(|c| c.snapshot())
    }

    /// Gives the answers to a job that is asking; it runs next.
    pub(crate) fn answer(
        &self,
        id: &str,
        answers: HashMap<String, Answer>,
    ) -> Result<Job, JobError> {
        let cell = self.find(id).ok_or(JobError::NotFound)?;
        let mut job = cell.lock();
        if job.state != JobState::Asking {
            return Err(JobError::NotAsking);
        }
        let tx = cell
            .answers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let Some(tx) = tx else {
            return Err(JobError::NotAsking);
        };
        if tx.send(answers).is_err() {
            return Err(JobError::NotAsking);
        }
        job.state = JobState::Running;
        self.publish_job(&job);
        Ok(job.clone())
    }

    /// Stops a job: one that is asking at once, one that is running once the item it is on is
    /// dealt with. A finished job stays as it is.
    pub(crate) fn cancel(&self, id: &str) -> Result<Job, JobError> {
        let cell = self.find(id).ok_or(JobError::NotFound)?;
        let snapshot = {
            let mut job = cell.lock();
            if job.state.finished() {
                return Ok(job.clone());
            }
            cell.cancel.cancel();
            if job.state != JobState::Asking {
                return Ok(job.clone());
            }
            job.state = JobState::Cancelled;
            job.current = None;
            self.publish_job(&job);
            job.clone()
        };
        self.ended(&cell);
        Ok(snapshot)
    }

    /// Takes a finished job off the list; one still going stays.
    pub(crate) fn dismiss(&self, id: &str) -> Result<(), JobError> {
        let mut cells = self.cells();
        let at = cells
            .iter()
            .position(|c| c.lock().id == id)
            .ok_or(JobError::NotFound)?;
        if cells[at].lock().state.finished() {
            cells.remove(at);
        }
        Ok(())
    }

    fn publish_job(&self, job: &Job) {
        (self.publish)(JOB_EVENT, json!({ "job": job.to_json() }));
    }

    /// Ends the job with `state` and tells the web apps, unless it ended already.
    fn finish(&self, cell: &Cell, state: JobState) {
        {
            let mut job = cell.lock();
            if job.state.finished() {
                return;
            }
            job.state = state;
            job.current = None;
            self.publish_job(&job);
        }
        self.ended(cell);
    }

    /// Notes that `cell` finished and drops the oldest finished jobs beyond [`KEEP_FINISHED`].
    fn ended(&self, cell: &Cell) {
        let order = self.finished.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = cell
            .ended
            .compare_exchange(0, order, Ordering::SeqCst, Ordering::SeqCst);
        let mut cells = self.cells();
        let mut done: Vec<u64> = cells
            .iter()
            .map(|c| c.ended.load(Ordering::SeqCst))
            .filter(|&e| e > 0)
            .collect();
        if done.len() <= KEEP_FINISHED {
            return;
        }
        done.sort_unstable();
        let cut = done[done.len() - KEEP_FINISHED - 1];
        cells.retain(|c| {
            let e = c.ended.load(Ordering::SeqCst);
            e == 0 || e > cut
        });
    }
}

#[cfg(test)]
mod tests;
