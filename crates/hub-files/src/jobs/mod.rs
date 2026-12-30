pub(crate) mod api;
mod run;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use hub_base::clock::Clock;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::manage::conflicts::{Answer, Conflict};
use super::manage::errors::ItemError;
use super::manage::protect::Protected;
use super::roots;
use super::trash::events::Publish;
use super::trash::{Trash, Volumes};

pub(crate) use run::{FileOpener, Opener};

pub(crate) const JOB_EVENT: &str = "files.job";

pub(crate) const KEEP_FINISHED: usize = 50;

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

#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub id: String,
    pub op: Op,
    pub dest: PathBuf,
    pub state: JobState,
    pub conflicts: Vec<Conflict>,
    pub done: u64,
    pub ok: u64,
    pub total: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub current: Option<String>,
    pub results: Vec<(String, ItemError)>,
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

    fn add_result(&mut self, rel: String, e: ItemError) {
        if !self.results.iter().any(|(r, _)| *r == rel) {
            self.results.push((rel, e));
        }
    }
}

pub(crate) struct Cell {
    job: Mutex<Job>,
    cancel: CancellationToken,
    answers: Mutex<Option<oneshot::Sender<HashMap<String, Answer>>>>,
    dirty: AtomicBool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobError {
    NotFound,
    NotAsking,
}

pub(crate) struct Jobs {
    trash: Arc<Trash>,
    protected: MakeProtected,
    volumes: Arc<dyn Volumes>,
    publish: Publish,
    clock: Arc<dyn Clock>,
    roots: roots::Deps,
    opener: Arc<dyn Opener>,
    list: Mutex<Vec<Arc<Cell>>>,
    finished: AtomicU64,
    #[cfg(feature = "test-hooks")]
    item_delay: std::sync::OnceLock<std::time::Duration>,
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

    pub(crate) fn list(&self) -> Vec<Job> {
        let cells: Vec<Arc<Cell>> = self.cells().clone();
        cells.iter().map(|c| c.snapshot()).collect()
    }

    #[cfg(test)]
    pub(crate) fn get(&self, id: &str) -> Option<Job> {
        self.find(id).map(|c| c.snapshot())
    }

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
