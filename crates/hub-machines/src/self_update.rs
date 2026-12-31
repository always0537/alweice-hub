use std::sync::Arc;
use std::time::Duration;

use hub_live::still_working::StillWorking;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};

use crate::machines::MachineId;

pub trait Updater: Send + Sync {
    fn latest(&self) -> Option<String>;
    fn check(&self);
    fn is_newer(&self, a: &str, b: &str) -> bool;
    fn start(&self) -> Result<(), StartFailure>;
    fn prepare(&self, by: AskedBy) -> Result<(), StartFailure>;
    fn install(&self, to: &str, by: AskedBy) -> Result<(), StartFailure>;
    fn discard(&self);
    fn installing(&self) -> bool;
    fn result(&self) -> Option<Progress>;
    fn clear(&self);
    fn release(&self, version: &str) -> Release;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskedBy {
    Web,
    Hub,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Preparing,
    Ready { to: String },
    Installing,
    Ended(UpdateResult),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub by: AskedBy,
    pub stage: Stage,
}

impl From<UpdateResult> for Progress {
    fn from(result: UpdateResult) -> Progress {
        Progress {
            by: AskedBy::Command,
            stage: match result {
                UpdateResult::PREPARING => Stage::Preparing,
                UpdateResult::INSTALLING => Stage::Installing,
                ended => Stage::Ended(ended),
            },
        }
    }
}

impl Progress {
    fn shown(self) -> UpdateResult {
        match self.stage {
            Stage::Preparing | Stage::Ready { .. } => UpdateResult::PREPARING,
            Stage::Installing => UpdateResult::INSTALLING,
            Stage::Ended(result) => result,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Release {
    Hashes(Vec<String>),
    NotReleased(String),
    Unavailable(String),
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFailure {
    Busy(String),
    Other(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    #[default]
    Installing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub to: String,
    #[serde(rename = "for")]
    pub held_by: Option<MachineId>,
    pub sessions: Vec<StillWorking>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateResult {
    Running {
        #[serde(default)]
        phase: Phase,
    },
    Waiting(Wait),
    Canceled,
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
    pub const PREPARING: UpdateResult = UpdateResult::Running {
        phase: Phase::Preparing,
    };
    pub const INSTALLING: UpdateResult = UpdateResult::Running {
        phase: Phase::Installing,
    };

    pub fn is_followed(&self) -> bool {
        matches!(
            self,
            UpdateResult::Running { .. } | UpdateResult::Waiting(_)
        )
    }

    pub fn is_installing(&self) -> bool {
        *self == UpdateResult::INSTALLING
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    Started,
    Running,
    Busy(String),
    Other(String),
}

pub const ENDED_WITHOUT_RESULT: &str = "The update ended without a result.";

pub const ALREADY_UPDATING: &str = "An update is already running. Wait for it to finish.";

const POLL: Duration = Duration::from_secs(1);

pub struct SelfUpdate {
    inner: Arc<Inner>,
}

struct Inner {
    updater: Arc<dyn Updater>,
    state: watch::Sender<Option<UpdateResult>>,
    taken_over: watch::Sender<bool>,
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

    pub(crate) fn current(&self) -> Option<UpdateResult> {
        self.inner.state.borrow().clone()
    }

    pub(crate) fn is_followed(&self) -> bool {
        self.current().is_some_and(|update| update.is_followed())
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Option<UpdateResult>> {
        self.inner.state.subscribe()
    }

    pub(crate) async fn begin(&self) -> Begin {
        let _gate = self.inner.gate.lock().await;
        if self.is_followed() {
            return Begin::Running;
        }
        let updater = self.inner.updater.clone();
        let started = tokio::task::spawn_blocking(move || updater.start())
            .await
            .unwrap_or_else(|e| Err(StartFailure::Other(e.to_string())));
        match started {
            Ok(()) => {
                self.inner
                    .state
                    .send_replace(Some(UpdateResult::INSTALLING));
                tokio::spawn(self.inner.clone().poll());
                Begin::Started
            }
            Err(StartFailure::Busy(m)) => Begin::Busy(m),
            Err(StartFailure::Other(m)) => Begin::Other(m),
        }
    }

    pub(crate) async fn take_over(&self) {
        let _gate = self.inner.gate.lock().await;
        if self.current().is_none() {
            match self.inner.read().await {
                None => {}
                Some(running) if running.is_followed() => {
                    self.inner
                        .state
                        .send_replace(Some(UpdateResult::INSTALLING));
                    tokio::spawn(self.inner.clone().poll());
                }
                Some(ended) => self.inner.end(ended).await,
            }
        }
        self.inner.taken_over.send_replace(true);
    }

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
            .map(Progress::shown)
    }

    async fn end(&self, result: UpdateResult) {
        self.state.send_replace(Some(result));
        let updater = self.updater.clone();
        let _ = tokio::task::spawn_blocking(move || updater.clear()).await;
    }

    async fn poll(self: Arc<Self>) {
        let mut missing = false;
        loop {
            tokio::time::sleep(POLL).await;
            match self.read().await {
                Some(running) if running.is_followed() => missing = false,
                None if !missing => missing = true,
                None => {
                    self.state
                        .send_replace(Some(UpdateResult::failed(ENDED_WITHOUT_RESULT)));
                    return;
                }
                Some(ended) => {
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
