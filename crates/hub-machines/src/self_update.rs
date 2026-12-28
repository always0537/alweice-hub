//! The core updating its own install: `update --background` started through an [`Updater`] the
//! executable hands in (the core cannot reach the CLI's release code, `update.json` or the
//! result file's format), then `update-result.json` read through it every second until the
//! update has ended. A core started while an update runs (the update restarts it) or after one
//! ended takes the result over from the core before it.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};

/// The update itself, done outside the core.
pub trait Updater: Send + Sync {
    /// The latest version this machine knows of; `None` when the update check is off or has
    /// not found one. Read again on every call.
    fn latest(&self) -> Option<String>;
    /// Looks for the latest version now and returns once done, so `latest` says what it found; a
    /// failure is only logged. Does nothing while the update check is off.
    fn check(&self);
    /// Whether version `a` is newer than `b`; `false` when either cannot be read.
    fn is_newer(&self, a: &str, b: &str) -> bool;
    /// Starts the update in the background and returns once it has said it runs.
    fn start(&self) -> Result<(), StartFailure>;
    /// How the update stands, from the result file; `None` when there is no file.
    fn result(&self) -> Option<UpdateResult>;
    /// Deletes the result file; a missing file is fine.
    fn clear(&self);
    /// What is known of the official release `version` (PRD-59). May go to the network.
    fn release(&self, version: &str) -> Release;
}

/// See [`Updater::release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Release {
    /// The SHA-256 of its executables (lowercase hex), from its signed checksums.
    Hashes(Vec<String>),
    /// There is no such release, or its checksums are not signed by us; why.
    NotReleased(String),
    /// It could not be asked; why.
    Unavailable(String),
    /// This build has no release key (test builds): nothing is checked.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFailure {
    /// Another install, uninstall or update holds the install lock; the line it printed.
    Busy(String),
    /// Anything else; why.
    Other(String),
}

/// How the update stands or ended: the result file's shapes without the update's pid and start
/// time. Fields without a value are written as `null`, not left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateResult {
    Running,
    /// `from` is `None` when the version before is not known (`update --recover` found the swap
    /// already finished).
    Done {
        from: Option<String>,
        to: String,
    },
    UpToDate {
        version: String,
    },
    Failed {
        step: Option<String>,
        message: String,
        log: Option<String>,
        kept: Option<String>,
        #[serde(rename = "rollbackFailed")]
        rollback_failed: bool,
    },
}

impl UpdateResult {
    /// A failure with only a message.
    pub fn failed(message: impl Into<String>) -> UpdateResult {
        UpdateResult::Failed {
            step: None,
            message: message.into(),
            log: None,
            kept: None,
            rollback_failed: false,
        }
    }
}

/// What [`SelfUpdate::begin`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    Started,
    /// An update was already running; nothing was started.
    Running,
    Busy(String),
    Other(String),
}

pub const ENDED_WITHOUT_RESULT: &str = "The update ended without a result.";

/// Why an update is refused while one runs: this machine's, or a remote machine's (PRD-35).
pub const ALREADY_UPDATING: &str = "An update is already running. Wait for it to finish.";

/// How often the result file is read while an update runs.
const POLL: Duration = Duration::from_secs(1);

/// This machine's update: the last state seen, kept until the next [`SelfUpdate::begin`].
pub struct SelfUpdate {
    inner: Arc<Inner>,
}

struct Inner {
    updater: Arc<dyn Updater>,
    state: watch::Sender<Option<UpdateResult>>,
    taken_over: watch::Sender<bool>,
    /// Held while deciding whether to start (and starting), and while the takeover reads the
    /// file, so only one of them ever starts the polling.
    gate: Mutex<()>,
}

impl SelfUpdate {
    pub fn new(updater: Arc<dyn Updater>) -> SelfUpdate {
        SelfUpdate {
            inner: Arc::new(Inner {
                updater,
                state: watch::channel(None).0,
                taken_over: watch::channel(false).0,
                gate: Mutex::new(()),
            }),
        }
    }

    pub fn updater(&self) -> &Arc<dyn Updater> {
        &self.inner.updater
    }

    /// The state now: `None` before any update this core knows of.
    pub(crate) fn current(&self) -> Option<UpdateResult> {
        self.inner.state.borrow().clone()
    }

    /// Sees every change of [`current`](Self::current).
    pub(crate) fn subscribe(&self) -> watch::Receiver<Option<UpdateResult>> {
        self.inner.state.subscribe()
    }

    /// Starts an update unless one runs. On a failed start the state stays as it was.
    pub(crate) async fn begin(&self) -> Begin {
        let _gate = self.inner.gate.lock().await;
        if matches!(self.current(), Some(UpdateResult::Running)) {
            return Begin::Running;
        }
        let updater = self.inner.updater.clone();
        let started = tokio::task::spawn_blocking(move || updater.start())
            .await
            .unwrap_or_else(|e| Err(StartFailure::Other(e.to_string())));
        match started {
            Ok(()) => {
                self.inner.state.send_replace(Some(UpdateResult::Running));
                tokio::spawn(self.inner.clone().poll());
                Begin::Started
            }
            Err(StartFailure::Busy(m)) => Begin::Busy(m),
            Err(StartFailure::Other(m)) => Begin::Other(m),
        }
    }

    /// Takes over what the core before this one left: an update still running is followed, a
    /// result is kept and its file deleted. Run once, when the core starts.
    pub(crate) async fn take_over(&self) {
        let _gate = self.inner.gate.lock().await;
        // An update begun before this got the gate already follows the file.
        if self.current().is_none() {
            match self.inner.read().await {
                None => {}
                Some(UpdateResult::Running) => {
                    self.inner.state.send_replace(Some(UpdateResult::Running));
                    tokio::spawn(self.inner.clone().poll());
                }
                Some(ended) => self.inner.end(ended).await,
            }
        }
        self.inner.taken_over.send_replace(true);
    }

    /// Completes once [`take_over`](Self::take_over) has read the file the first time, whatever
    /// it found.
    pub(crate) async fn taken_over(&self) {
        let mut rx = self.inner.taken_over.subscribe();
        let _ = rx.wait_for(|done| *done).await;
    }
}

impl Inner {
    async fn read(&self) -> Option<UpdateResult> {
        let updater = self.updater.clone();
        tokio::task::spawn_blocking(move || updater.result())
            .await
            .ok()
            .flatten()
    }

    async fn end(&self, result: UpdateResult) {
        self.state.send_replace(Some(result));
        let updater = self.updater.clone();
        let _ = tokio::task::spawn_blocking(move || updater.clear()).await;
    }

    /// Reads the file every second until it no longer says `running`. A missing file is read
    /// once more before it counts: the update replaces it whole, so it is not expected to go
    /// away, but a second look costs only a second.
    async fn poll(self: Arc<Self>) {
        let mut missing = false;
        loop {
            tokio::time::sleep(POLL).await;
            match self.read().await {
                Some(UpdateResult::Running) => missing = false,
                None if !missing => missing = true,
                None => {
                    self.state
                        .send_replace(Some(UpdateResult::failed(ENDED_WITHOUT_RESULT)));
                    return;
                }
                Some(ended) => {
                    // Once the result is out, a `begin` may start the next update, which writes
                    // a new file: the gate keeps it waiting until this one is deleted.
                    let _gate = self.gate.lock().await;
                    self.end(ended).await;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
