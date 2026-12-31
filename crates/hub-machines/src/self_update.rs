use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use hub_live::still_working::StillWorking;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, broadcast, watch};
use tokio::task::JoinHandle;

use crate::machines::MachineId;

pub trait Updater: Send + Sync {
    fn latest(&self) -> Option<String>;
    fn check(&self);
    fn is_newer(&self, a: &str, b: &str) -> bool;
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
    PreparingCutOff,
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

#[async_trait]
pub trait SessionsForUpdate: Send + Sync {
    async fn ask_to_stop(&self);
    fn waiting(&self) -> watch::Receiver<Vec<StillWorking>>;
    async fn go_on(&self);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    Now,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NotWaiting;

enum Next {
    Install,
    Cancel,
    Wait,
}

pub const ENDED_WITHOUT_RESULT: &str = "The update ended without a result.";

pub const ALREADY_UPDATING: &str = "An update is already running. Wait for it to finish.";

const POLL: Duration = Duration::from_secs(1);
const CHANGES_KEPT: usize = 256;

pub struct SelfUpdate {
    inner: Arc<Inner>,
    run: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Debug, Clone)]
struct State {
    update: Option<UpdateResult>,
    hub_stops: bool,
}

struct Inner {
    updater: Arc<dyn Updater>,
    sessions: OnceLock<Arc<dyn SessionsForUpdate>>,
    state: watch::Sender<State>,
    changes: broadcast::Sender<UpdateResult>,
    taken_over: watch::Sender<bool>,
}

impl SelfUpdate {
    pub fn new(updater: Arc<dyn Updater>) -> SelfUpdate {
        let state = State {
            update: None,
            hub_stops: false,
        };
        SelfUpdate {
            inner: Arc::new(Inner {
                updater,
                sessions: OnceLock::new(),
                state: watch::channel(state).0,
                changes: broadcast::channel(CHANGES_KEPT).0,
                taken_over: watch::channel(false).0,
            }),
            run: Mutex::default(),
        }
    }

    pub(crate) fn set_sessions(&self, sessions: Arc<dyn SessionsForUpdate>) {
        let _ = self.inner.sessions.set(sessions);
    }

    pub fn updater(&self) -> &Arc<dyn Updater> {
        &self.inner.updater
    }

    pub(crate) fn current(&self) -> Option<UpdateResult> {
        self.inner.state.borrow().update.clone()
    }

    pub(crate) fn is_followed(&self) -> bool {
        self.current().is_some_and(|update| update.is_followed())
    }

    pub(crate) fn changes(&self) -> broadcast::Receiver<UpdateResult> {
        self.inner.changes.subscribe()
    }

    pub(crate) async fn ended(&self) -> Option<UpdateResult> {
        let mut state = self.inner.state.subscribe();
        let is_followed = |state: &State| {
            let update = state.update.as_ref();
            update.is_some_and(UpdateResult::is_followed)
        };
        let ended = state.wait_for(|state| !is_followed(state)).await;
        ended.ok().and_then(|state| state.update.clone())
    }

    pub(crate) fn hub_stops(&self) {
        self.inner.state.send_if_modified(|state| {
            state.hub_stops = true;
            false
        });
    }

    pub(crate) async fn begin(&self, by: AskedBy) -> Begin {
        let mut run = self.run.lock().await;
        if self.is_followed() {
            return Begin::Running;
        }
        if let Some(before) = run.take() {
            let _ = before.await;
        }
        match self.inner.start(move |updater| updater.prepare(by)).await {
            Ok(()) => {
                self.inner.show(UpdateResult::PREPARING);
                *run = Some(tokio::spawn(self.inner.clone().update(by)));
                Begin::Started
            }
            Err(StartFailure::Busy(m)) => Begin::Busy(m),
            Err(StartFailure::Other(m)) => Begin::Other(m),
        }
    }

    pub(crate) fn press(&self, button: Button) -> Result<(), NotWaiting> {
        let mut result = Err(NotWaiting);
        self.inner.change(|state| {
            if state.hub_stops || !matches!(state.update, Some(UpdateResult::Waiting(_))) {
                return None;
            }
            result = Ok(());
            Some(match button {
                Button::Now => UpdateResult::INSTALLING,
                Button::Cancel => UpdateResult::Canceled,
            })
        });
        result
    }

    pub(crate) async fn take_over(&self) {
        let mut run = self.run.lock().await;
        if self.current().is_none() {
            match self.inner.read().await {
                None => {}
                Some(Stage::Preparing | Stage::PreparingCutOff | Stage::Ready { .. }) => {
                    self.inner.clear().await;
                    self.inner.discard().await;
                }
                Some(Stage::Installing) => {
                    self.inner.show(UpdateResult::INSTALLING);
                    *run = Some(tokio::spawn(self.inner.clone().follow_install()));
                }
                Some(Stage::Ended(result)) => self.inner.end(result).await,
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
    async fn blocking<T: Send + 'static>(
        &self,
        run: impl FnOnce(&dyn Updater) -> T + Send + 'static,
    ) -> Result<T, String> {
        let updater = self.updater.clone();
        tokio::task::spawn_blocking(move || run(&*updater))
            .await
            .map_err(|e| e.to_string())
    }

    async fn start(
        &self,
        run: impl FnOnce(&dyn Updater) -> Result<(), StartFailure> + Send + 'static,
    ) -> Result<(), StartFailure> {
        let started = self.blocking(run).await;
        started.unwrap_or_else(|e| Err(StartFailure::Other(e)))
    }

    async fn read(&self) -> Option<Stage> {
        let progress = self.blocking(|updater| updater.result()).await;
        progress.ok().flatten().map(|progress| progress.stage)
    }

    async fn clear(&self) {
        let _ = self.blocking(|updater| updater.clear()).await;
    }

    async fn discard(&self) {
        let _ = self.blocking(|updater| updater.discard()).await;
    }

    fn change(&self, next: impl FnOnce(&State) -> Option<UpdateResult>) {
        self.state.send_if_modified(|state| {
            let next = next(state).filter(|next| state.update.as_ref() != Some(next));
            let Some(next) = next else {
                return false;
            };
            state.update = Some(next.clone());
            let _ = self.changes.send(next);
            true
        });
    }

    fn show(&self, update: UpdateResult) {
        self.change(|_| Some(update));
    }

    async fn end(&self, result: UpdateResult) {
        self.clear().await;
        self.show(result);
    }

    async fn update(self: Arc<Self>, by: AskedBy) {
        let to = match self.poll(|stage| *stage == Stage::Preparing).await {
            Some(Stage::Ready { to }) => to,
            Some(Stage::Installing) => {
                self.show(UpdateResult::INSTALLING);
                return self.follow_install().await;
            }
            ended => return self.end(result_of(ended)).await,
        };
        self.clear().await;
        if let Some(sessions) = self.sessions.get() {
            sessions.ask_to_stop().await;
            let is_canceled = !self.may_install(&**sessions, &to).await;
            if is_canceled {
                self.go_on().await;
                return self.discard().await;
            }
        } else {
            self.show(UpdateResult::INSTALLING);
        }
        let result = self.install(to, by).await;
        self.clear().await;
        self.go_on().await;
        self.show(result);
    }

    async fn may_install(&self, sessions: &dyn SessionsForUpdate, to: &str) -> bool {
        let mut waiting = sessions.waiting();
        let mut state = self.state.subscribe();
        loop {
            let wait = Wait {
                to: to.to_string(),
                held_by: None,
                sessions: waiting.borrow_and_update().clone(),
            };
            match self.decide(wait) {
                Next::Install => return true,
                Next::Cancel => return false,
                Next::Wait => {}
            }
            tokio::select! {
                Ok(()) = waiting.changed() => {}
                Ok(()) = state.changed() => {}
                else => return false,
            }
        }
    }

    fn decide(&self, wait: Wait) -> Next {
        let mut next = Next::Wait;
        self.change(|state| match &state.update {
            _ if state.hub_stops => None,
            Some(UpdateResult::INSTALLING) => {
                next = Next::Install;
                None
            }
            Some(UpdateResult::Canceled) => {
                next = Next::Cancel;
                None
            }
            _ if wait.sessions.is_empty() => {
                next = Next::Install;
                Some(UpdateResult::INSTALLING)
            }
            _ => Some(UpdateResult::Waiting(wait)),
        });
        next
    }

    async fn install(&self, to: String, by: AskedBy) -> UpdateResult {
        match self.start(move |updater| updater.install(&to, by)).await {
            Ok(()) => self.install_ended().await,
            Err(StartFailure::Busy(m) | StartFailure::Other(m)) => UpdateResult::failed(m),
        }
    }

    async fn go_on(&self) {
        if let Some(sessions) = self.sessions.get() {
            sessions.go_on().await;
        }
    }

    async fn follow_install(self: Arc<Self>) {
        let result = self.install_ended().await;
        self.end(result).await;
    }

    async fn install_ended(&self) -> UpdateResult {
        result_of(self.poll(|stage| *stage == Stage::Installing).await)
    }

    async fn poll(&self, goes_on: fn(&Stage) -> bool) -> Option<Stage> {
        let mut missing = false;
        loop {
            tokio::time::sleep(POLL).await;
            match self.read().await {
                Some(stage) if goes_on(&stage) => missing = false,
                None if !missing => missing = true,
                ended => return ended,
            }
        }
    }
}

fn result_of(ended: Option<Stage>) -> UpdateResult {
    match ended {
        Some(Stage::Ended(result)) => result,
        _ => UpdateResult::failed(ENDED_WITHOUT_RESULT),
    }
}

#[cfg(test)]
mod tests;
