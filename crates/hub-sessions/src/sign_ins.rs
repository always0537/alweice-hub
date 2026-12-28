//! Signing in to the agents' accounts (PRD-45): at most one sign-in per agent, each a task that
//! runs [`AgentKind::sign_in`] and keeps what the user has to do next.
//!
//! All of it is in memory only. The link and the code let whoever has them sign in, so they are
//! never logged, sent as an event or stored (ADR-45-2): the web app asks for them, and they are
//! forgotten as soon as the sign-in is over. That is also why [`SignInView`] has no `Debug`.
//!
//! A sign-in goes on when the browser that started it locks or goes away. It ends by itself,
//! after [`LIMIT`], when it is cancelled, when its agent is removed, or when the core stops.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use hub_agent_base::session::AgentCtx;
use hub_agent_base::sign_in::{SignInError, SignInIo, SignInStep};
use hub_agent_base::{AgentEnv, AgentKind};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use hub_base::log::Log;

pub(crate) mod api;

#[cfg(test)]
mod tests;

/// How long the user has, from the start (PRD-45 decision 13).
pub(crate) const LIMIT: Duration = Duration::from_secs(15 * 60);

/// How long the result is kept, for the other devices and for one that was locked.
pub(crate) const KEEP: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SignInState {
    Starting,
    PasteCode,
    EnterCode,
    Checking,
    Succeeded,
    Cancelled,
    TimedOut,
    Failed,
}

impl SignInState {
    fn is_over(self) -> bool {
        match self {
            SignInState::Starting
            | SignInState::PasteCode
            | SignInState::EnterCode
            | SignInState::Checking => false,
            SignInState::Succeeded
            | SignInState::Cancelled
            | SignInState::TimedOut
            | SignInState::Failed => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FailReason {
    CodeNotAccepted,
    NoLink,
    Stopped,
}

impl From<SignInError> for FailReason {
    fn from(error: SignInError) -> FailReason {
        match error {
            SignInError::CodeRejected | SignInError::Refused => FailReason::CodeNotAccepted,
            SignInError::NoLink => FailReason::NoLink,
            SignInError::CliNotFound | SignInError::Start | SignInError::Ended { .. } => {
                FailReason::Stopped
            }
        }
    }
}

/// A sign-in as the API shows it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInView {
    pub agent_id: String,
    pub attempt: String,
    pub state: SignInState,
    pub url: Option<String>,
    pub code: Option<String>,
    pub incomplete: bool,
    pub reason: Option<FailReason>,
}

/// The account to sign in.
pub(crate) struct Account {
    pub agent_id: String,
    pub kind: &'static dyn AgentKind,
    pub env: AgentEnv,
    /// `None` for the kind's default folder.
    pub dir: Option<PathBuf>,
}

/// Told the agent's id once its sign-in shows as succeeded. Must not block.
pub(crate) type OnSuccess = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) struct Settings {
    /// [`LIMIT`] but in tests.
    pub limit: Duration,
    /// [`KEEP`] but in tests.
    pub keep: Duration,
    pub on_success: OnSuccess,
}

/// The core is stopping: no sign-in starts any more.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stopping;

/// The code was not taken: it is for a sign-in that is over, or one not waiting for a code.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Changed;

#[derive(Clone)]
pub struct SignIns(Arc<Inner>);

struct Inner {
    log: Log,
    settings: Settings,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    /// By agent id.
    sign_ins: BTreeMap<String, SignIn>,
    /// Every task not seen ending yet, also of a sign-in that is over or forgotten: stopping
    /// waits for them, as a task being aborted still has its CLI to end.
    tasks: JoinSet<()>,
    stopping: bool,
}

struct SignIn {
    attempt: String,
    state: SignInState,
    /// Kept while a code is checked, when it is not shown: the CLI may ask for another one.
    url: Option<String>,
    code: Option<String>,
    incomplete: bool,
    reason: Option<FailReason>,
    codes: mpsc::UnboundedSender<String>,
    task: AbortHandle,
    over_at: Option<Instant>,
}

impl SignIn {
    fn view(&self, agent_id: &str) -> SignInView {
        let shown = matches!(self.state, SignInState::PasteCode | SignInState::EnterCode);
        SignInView {
            agent_id: agent_id.to_string(),
            attempt: self.attempt.clone(),
            state: self.state,
            url: self.url.clone().filter(|_| shown),
            code: self.code.clone().filter(|_| shown),
            incomplete: self.incomplete,
            reason: self.reason,
        }
    }

    fn take_step(&mut self, step: SignInStep) {
        match (self.state, step) {
            (SignInState::Starting, SignInStep::PasteCode { url }) => {
                self.state = SignInState::PasteCode;
                self.url = Some(url);
            }
            (SignInState::Starting, SignInStep::EnterCode { url, code }) => {
                self.state = SignInState::EnterCode;
                self.url = Some(url);
                self.code = Some(code);
            }
            (SignInState::Checking, SignInStep::IncompleteCode) => {
                self.state = SignInState::PasteCode;
                self.incomplete = true;
            }
            _ => {}
        }
    }

    fn end(&mut self, state: SignInState, reason: Option<FailReason>) {
        self.state = state;
        self.reason = reason;
        self.url = None;
        self.code = None;
        self.incomplete = false;
        self.over_at = Some(Instant::now());
    }
}

impl Held {
    fn drop_old(&mut self, keep: Duration) {
        self.sign_ins
            .retain(|_, s| s.over_at.is_none_or(|at| at.elapsed() < keep));
    }

    /// The agent's sign-in, when it is this one and not over yet. Every change goes through
    /// here: a sign-in can be cancelled in the same moment as it succeeds.
    fn going_on(&mut self, agent_id: &str, attempt: &str) -> Option<&mut SignIn> {
        self.sign_ins
            .get_mut(agent_id)
            .filter(|s| s.attempt == attempt && !s.state.is_over())
    }
}

impl SignIns {
    pub(crate) fn new(log: Log, settings: Settings) -> SignIns {
        SignIns(Arc::new(Inner {
            log,
            settings,
            held: Mutex::default(),
        }))
    }

    /// Every sign-in still kept, in agent id order.
    pub(crate) fn list(&self) -> Vec<SignInView> {
        let mut held = self.0.lock();
        held.drop_old(self.0.settings.keep);
        held.sign_ins.iter().map(|(id, s)| s.view(id)).collect()
    }

    /// The agent's sign-in, unless there is none or it is over.
    pub(crate) fn running(&self, agent_id: &str) -> Option<SignInView> {
        let held = self.0.lock();
        let sign_in = held.sign_ins.get(agent_id)?;
        (!sign_in.state.is_over()).then(|| sign_in.view(agent_id))
    }

    /// Starts a sign-in, or gives the agent's one that goes on. Call it in a Tokio runtime.
    pub(crate) fn start(&self, account: Account) -> Result<SignInView, Stopping> {
        let inner = &self.0;
        let mut held = inner.lock();
        if held.stopping {
            return Err(Stopping);
        }
        while held.tasks.try_join_next().is_some() {}
        held.drop_old(inner.settings.keep);
        let agent_id = account.agent_id.clone();
        if let Some(sign_in) = held.sign_ins.get(&agent_id)
            && !sign_in.state.is_over()
        {
            return Ok(sign_in.view(&agent_id));
        }
        let attempt = ulid::Ulid::new().to_string();
        let (codes, code_rx) = mpsc::unbounded_channel();
        // Weak: the tasks are held in what this would keep alive.
        let task = held.tasks.spawn(run(
            Arc::downgrade(inner),
            account,
            attempt.clone(),
            code_rx,
            Instant::now() + inner.settings.limit,
        ));
        inner.log.info(&format!("sign-in {agent_id} started"));
        let sign_in = SignIn {
            attempt,
            state: SignInState::Starting,
            url: None,
            code: None,
            incomplete: false,
            reason: None,
            codes,
            task,
            over_at: None,
        };
        let view = sign_in.view(&agent_id);
        held.sign_ins.insert(agent_id, sign_in);
        Ok(view)
    }

    /// Hands the pasted code to the CLI. Of two sent at once only the first is taken.
    pub(crate) fn send_code(
        &self,
        agent_id: &str,
        attempt: &str,
        code: String,
    ) -> Result<(), Changed> {
        let mut held = self.0.lock();
        let sign_in = held.going_on(agent_id, attempt).ok_or(Changed)?;
        if sign_in.state != SignInState::PasteCode {
            return Err(Changed);
        }
        // Fails when the sign-in just ended by itself, which shows in a moment.
        sign_in.codes.send(code).map_err(|_| Changed)?;
        sign_in.state = SignInState::Checking;
        sign_in.incomplete = false;
        Ok(())
    }

    /// Cancels the sign-in; nothing when it is over or another one.
    pub(crate) fn cancel(&self, agent_id: &str, attempt: &str) {
        let mut held = self.0.lock();
        if let Some(sign_in) = held.going_on(agent_id, attempt) {
            sign_in.end(SignInState::Cancelled, None);
            sign_in.task.abort();
            self.0.log.info(&format!("sign-in {agent_id} cancelled"));
        }
    }

    /// The agent is gone: its sign-in and its result go too.
    pub fn forget(&self, agent_id: &str) {
        if let Some(sign_in) = self.0.lock().sign_ins.remove(agent_id) {
            sign_in.task.abort();
        }
    }

    /// The core stops: drops every sign-in and returns once their CLIs have been ended.
    pub(crate) async fn shutdown(&self) {
        let mut tasks = {
            let mut held = self.0.lock();
            held.stopping = true;
            held.sign_ins.clear();
            std::mem::take(&mut held.tasks)
        };
        tasks.shutdown().await;
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn take_step(&self, agent_id: &str, attempt: &str, step: SignInStep) {
        if let Some(sign_in) = self.lock().going_on(agent_id, attempt) {
            sign_in.take_step(step);
        }
    }

    /// `result` is `None` when the time was up.
    fn finish(&self, account: &Account, attempt: &str, result: Option<Result<(), SignInError>>) {
        let agent_id = &account.agent_id;
        {
            let mut held = self.lock();
            let Some(sign_in) = held.going_on(agent_id, attempt) else {
                return;
            };
            let outcome = match result {
                Some(Ok(())) => {
                    // First: whoever sees it succeeded must find the agent signed in.
                    account.kind.sign_in_changed(&account.env);
                    sign_in.end(SignInState::Succeeded, None);
                    "succeeded".to_string()
                }
                Some(Err(error)) => {
                    sign_in.end(SignInState::Failed, Some(error.into()));
                    format!("failed: {}", error_word(error))
                }
                None => {
                    sign_in.end(SignInState::TimedOut, None);
                    "timed_out".to_string()
                }
            };
            self.log.info(&format!("sign-in {agent_id} {outcome}"));
        }
        if result == Some(Ok(())) {
            (self.settings.on_success)(agent_id);
        }
    }
}

/// The error in the log.
fn error_word(error: SignInError) -> String {
    match error {
        SignInError::CliNotFound => "no_cli".to_string(),
        SignInError::Start => "start".to_string(),
        SignInError::NoLink => "no_link".to_string(),
        SignInError::CodeRejected => "code_rejected".to_string(),
        SignInError::Refused => "refused".to_string(),
        SignInError::Ended { code: None } => "ended".to_string(),
        SignInError::Ended { code: Some(code) } => format!("ended {code}"),
    }
}

/// One sign-in, until it is over or `deadline`. Aborting it ends the CLI.
async fn run(
    inner: Weak<Inner>,
    account: Account,
    attempt: String,
    codes: mpsc::UnboundedReceiver<String>,
    deadline: Instant,
) {
    let (steps_tx, mut steps) = mpsc::unbounded_channel();
    let io = SignInIo {
        steps: steps_tx,
        codes,
    };
    let ctx = AgentCtx {
        env: &account.env,
        dir: account.dir.as_deref(),
    };
    let mut signing_in = account.kind.sign_in(ctx, io);
    let result = loop {
        tokio::select! {
            biased;
            result = &mut signing_in => break Some(result),
            () = tokio::time::sleep_until(deadline) => break None,
            Some(step) = steps.recv() => {
                let Some(inner) = inner.upgrade() else { return };
                inner.take_step(&account.agent_id, &attempt, step);
            }
        }
    };
    // Ends the CLI of one that timed out before it shows as over.
    drop(signing_in);
    if let Some(inner) = inner.upgrade() {
        inner.finish(&account, &attempt, result);
    }
}
