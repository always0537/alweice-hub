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

#[async_trait]
pub(crate) trait AroundTheInstall: Send + Sync {
    fn held_by(&self) -> Option<MachineId>;
    fn changes(&self) -> watch::Receiver<()>;
    async fn before(&self) -> Result<(), String>;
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
pub(crate) enum NotPressed {
    NotWaiting,
    Held,
}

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
    by: AskedBy,
    waits_for_no_session: bool,
    hub_stops: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub update: UpdateResult,
    pub by: AskedBy,
}

struct Inner {
    updater: Arc<dyn Updater>,
    around: Arc<dyn AroundTheInstall>,
    sessions: OnceLock<Arc<dyn SessionsForUpdate>>,
    state: watch::Sender<State>,
    changes: broadcast::Sender<Change>,
    taken_over: watch::Sender<bool>,
}

impl SelfUpdate {
    pub(crate) fn new(updater: Arc<dyn Updater>, around: Arc<dyn AroundTheInstall>) -> SelfUpdate {
        let state = State {
            update: None,
            by: AskedBy::Command,
            waits_for_no_session: false,
            hub_stops: false,
        };
        SelfUpdate {
            inner: Arc::new(Inner {
                updater,
                around,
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

    pub(crate) fn changes(&self) -> broadcast::Receiver<Change> {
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
                self.inner.change(|state| {
                    state.waits_for_no_session = false;
                    state.by = by;
                    Some(UpdateResult::PREPARING)
                });
                *run = Some(tokio::spawn(self.inner.clone().update(by)));
                Begin::Started
            }
            Err(StartFailure::Busy(m)) => Begin::Busy(m),
            Err(StartFailure::Other(m)) => Begin::Other(m),
        }
    }

    pub(crate) fn press(&self, button: Button) -> Result<(), NotPressed> {
        let held_by = self.inner.around.held_by();
        let mut result = Err(NotPressed::NotWaiting);
        self.inner.change(|state| {
            let Some(UpdateResult::Waiting(wait)) = &state.update else {
                return None;
            };
            if state.hub_stops {
                return None;
            }
            if button == Button::Now && wait.held_by.is_some() {
                result = Err(NotPressed::Held);
                return None;
            }
            result = Ok(());
            if button == Button::Cancel {
                return Some(UpdateResult::Canceled);
            }
            let wait = Wait {
                held_by,
                ..wait.clone()
            };
            state.waits_for_no_session = true;
            Some(state.installs_or_waits(wait))
        });
        result
    }

    pub(crate) fn before_it_installs<T>(&self, join: impl FnOnce() -> T) -> Option<T> {
        let state = self.inner.state.borrow();
        let update = state.update.as_ref()?;
        (update.is_followed() && !update.is_installing()).then(join)
    }

    pub(crate) async fn take_over(&self) {
        let mut run = self.run.lock().await;
        if self.current().is_none() {
            let (by, stage) = match self.inner.read().await {
                Some(Progress { by, stage }) => (by, Some(stage)),
                None => (AskedBy::Command, None),
            };
            match stage {
                None => self.inner.discard().await,
                Some(Stage::Preparing | Stage::PreparingCutOff | Stage::Ready { .. }) => {
                    self.inner.clear().await;
                    self.inner.discard().await;
                }
                Some(Stage::Installing) => {
                    self.inner.show_as(by, UpdateResult::INSTALLING);
                    *run = Some(tokio::spawn(self.inner.clone().follow_install()));
                }
                Some(Stage::Ended(result)) => {
                    self.inner.clear().await;
                    self.inner.show_as(by, result);
                }
            }
        }
        self.inner.taken_over.send_replace(true);
    }

    pub(crate) async fn taken_over(&self) {
        let mut rx = self.inner.taken_over.subscribe();
        let _ = rx.wait_for(|done| *done).await;
    }
}

impl State {
    fn installs_or_waits(&self, wait: Wait) -> UpdateResult {
        let is_ready = self.waits_for_no_session || wait.sessions.is_empty();
        match wait.held_by {
            None if is_ready => UpdateResult::INSTALLING,
            held_by => UpdateResult::Waiting(Wait {
                held_by: held_by.filter(|_| is_ready),
                ..wait
            }),
        }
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

    async fn read(&self) -> Option<Progress> {
        let progress = self.blocking(|updater| updater.result()).await;
        progress.ok().flatten()
    }

    async fn clear(&self) {
        let _ = self.blocking(|updater| updater.clear()).await;
    }

    async fn discard(&self) {
        let _ = self.blocking(|updater| updater.discard()).await;
    }

    fn change(&self, next: impl FnOnce(&mut State) -> Option<UpdateResult>) {
        self.state.send_if_modified(|state| {
            let next = next(state).filter(|next| state.update.as_ref() != Some(next));
            let Some(next) = next else {
                return false;
            };
            state.update = Some(next.clone());
            let _ = self.changes.send(Change {
                update: next,
                by: state.by,
            });
            true
        });
    }

    fn show(&self, update: UpdateResult) {
        self.change(|_| Some(update));
    }

    fn show_as(&self, by: AskedBy, update: UpdateResult) {
        self.change(|state| {
            state.by = by;
            Some(update)
        });
    }

    async fn end(&self, result: UpdateResult) {
        self.clear().await;
        self.show(result);
    }

    async fn update(self: Arc<Self>, by: AskedBy) {
        let to = match self.poll(|stage| *stage == Stage::Preparing).await {
            Some(Progress {
                stage: Stage::Ready { to },
                ..
            }) => to,
            Some(Progress {
                stage: Stage::Installing,
                by,
            }) => {
                self.show_as(by, UpdateResult::INSTALLING);
                return self.follow_install().await;
            }
            ended => return self.end(result_of(ended)).await,
        };
        self.clear().await;
        if let Some(sessions) = self.sessions.get() {
            sessions.ask_to_stop().await;
        }
        let is_canceled = !self.may_install(&to).await;
        if is_canceled {
            self.go_on().await;
            return self.discard().await;
        }
        let result = self.install(to, by).await;
        self.clear().await;
        self.go_on().await;
        self.show(result);
    }

    async fn may_install(&self, to: &str) -> bool {
        let (_none, nobody) = watch::channel(Vec::new());
        let sessions = self.sessions.get();
        let mut waiting = sessions.map_or(nobody, |sessions| sessions.waiting());
        let mut around = self.around.changes();
        let mut state = self.state.subscribe();
        loop {
            let wait = Wait {
                to: to.to_string(),
                held_by: self.around.held_by(),
                sessions: waiting.borrow_and_update().clone(),
            };
            match self.decide(wait) {
                Next::Install => return true,
                Next::Cancel => return false,
                Next::Wait => {}
            }
            tokio::select! {
                Ok(()) = waiting.changed() => {}
                Ok(()) = around.changed() => {}
                Ok(()) = state.changed() => {}
                else => return false,
            }
        }
    }

    fn decide(&self, wait: Wait) -> Next {
        let mut next = Next::Wait;
        self.change(|state| {
            if state.hub_stops {
                return None;
            }
            let update = match &state.update {
                Some(decided @ (UpdateResult::INSTALLING | UpdateResult::Canceled)) => {
                    decided.clone()
                }
                _ => state.installs_or_waits(wait),
            };
            next = match update {
                UpdateResult::INSTALLING => Next::Install,
                UpdateResult::Canceled => Next::Cancel,
                _ => Next::Wait,
            };
            Some(update)
        });
        next
    }

    async fn install(&self, to: String, by: AskedBy) -> UpdateResult {
        match self.start_install(to, by).await {
            Ok(()) => self.install_ended().await,
            Err(why) => {
                self.discard().await;
                UpdateResult::failed(why)
            }
        }
    }

    async fn start_install(&self, to: String, by: AskedBy) -> Result<(), String> {
        self.around.before().await?;
        let started = self.start(move |updater| updater.install(&to, by)).await;
        started.map_err(|e| match e {
            StartFailure::Busy(why) | StartFailure::Other(why) => why,
        })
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

    async fn poll(&self, goes_on: fn(&Stage) -> bool) -> Option<Progress> {
        let mut missing = false;
        loop {
            tokio::time::sleep(POLL).await;
            match self.read().await {
                Some(progress) if goes_on(&progress.stage) => missing = false,
                None if !missing => missing = true,
                ended => return ended,
            }
        }
    }
}

fn result_of(ended: Option<Progress>) -> UpdateResult {
    match ended.map(|progress| progress.stage) {
        Some(Stage::Ended(result)) => result,
        _ => UpdateResult::failed(ENDED_WITHOUT_RESULT),
    }
}

#[cfg(test)]
mod tests;
