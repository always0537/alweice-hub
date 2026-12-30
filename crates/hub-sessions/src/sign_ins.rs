//! The link and the code let whoever has them sign in: they are never logged, sent as an event
//! or stored, and [`SignInView`] has no `Debug`.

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

pub(crate) const LIMIT: Duration = Duration::from_secs(15 * 60);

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

pub(crate) struct Account {
    pub agent_id: String,
    pub kind: &'static dyn AgentKind,
    pub env: AgentEnv,
    pub dir: Option<PathBuf>,
}

pub(crate) type OnSuccess = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) struct Settings {
    pub limit: Duration,
    pub keep: Duration,
    pub on_success: OnSuccess,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stopping;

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
    sign_ins: BTreeMap<String, SignIn>,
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

    pub(crate) fn list(&self) -> Vec<SignInView> {
        let mut held = self.0.lock();
        held.drop_old(self.0.settings.keep);
        held.sign_ins.iter().map(|(id, s)| s.view(id)).collect()
    }

    pub(crate) fn running(&self, agent_id: &str) -> Option<SignInView> {
        let held = self.0.lock();
        let sign_in = held.sign_ins.get(agent_id)?;
        (!sign_in.state.is_over()).then(|| sign_in.view(agent_id))
    }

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
        sign_in.codes.send(code).map_err(|_| Changed)?;
        sign_in.state = SignInState::Checking;
        sign_in.incomplete = false;
        Ok(())
    }

    pub(crate) fn cancel(&self, agent_id: &str, attempt: &str) {
        let mut held = self.0.lock();
        if let Some(sign_in) = held.going_on(agent_id, attempt) {
            sign_in.end(SignInState::Cancelled, None);
            sign_in.task.abort();
            self.0.log.info(&format!("sign-in {agent_id} cancelled"));
        }
    }

    pub fn forget(&self, agent_id: &str) {
        if let Some(sign_in) = self.0.lock().sign_ins.remove(agent_id) {
            sign_in.task.abort();
        }
    }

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

    fn finish(&self, account: &Account, attempt: &str, result: Option<Result<(), SignInError>>) {
        let agent_id = &account.agent_id;
        {
            let mut held = self.lock();
            let Some(sign_in) = held.going_on(agent_id, attempt) else {
                return;
            };
            let outcome = match result {
                Some(Ok(())) => {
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
    drop(signing_in);
    if let Some(inner) = inner.upgrade() {
        inner.finish(&account, &attempt, result);
    }
}
