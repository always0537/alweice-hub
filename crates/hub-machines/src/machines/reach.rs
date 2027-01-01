use std::sync::Arc;
use std::time::Duration;

use hub_mask::mask_within;
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{
    Entry, Inner, MachineId, MachineRow, MachineState, Machines, OpenError, Reason, pinned_of,
    ssh_failed,
};

#[cfg(test)]
mod tests;

pub const RECONNECT_EVERY: Duration = Duration::from_secs(60);

const SCRIPT_RESTS_FOR: Duration = Duration::from_secs(10 * 60);

const ERROR_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    User,
    Hub,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cause {
    Needed(Needs),
    Connect,
    Background,
}

impl Cause {
    fn is_shown(self) -> bool {
        self != Cause::Background
    }

    fn may_run_script(self, entry: &Entry) -> bool {
        match self {
            Cause::Needed(Needs::User) => true,
            Cause::Needed(Needs::Hub) => entry
                .script_failed_at
                .is_none_or(|at| at.elapsed() >= SCRIPT_RESTS_FOR),
            Cause::Connect | Cause::Background => false,
        }
    }

    fn tries_after(self, reason: Option<Reason>) -> bool {
        match self {
            Cause::Needed(Needs::User) | Cause::Connect => true,
            Cause::Needed(Needs::Hub) | Cause::Background => {
                !reason.is_some_and(Reason::needs_the_user)
            }
        }
    }
}

impl Reason {
    pub fn needs_the_user(self) -> bool {
        match self {
            Reason::AuthFailed
            | Reason::HostKeyChanged
            | Reason::HostKeyUnknown
            | Reason::Unofficial
            | Reason::HubMissing => true,
            Reason::Unreachable
            | Reason::Timeout
            | Reason::StartFailed
            | Reason::SshMissing
            | Reason::Disconnected => false,
        }
    }
}

pub(super) struct Attempt {
    over: CancellationToken,
    is_shown: bool,
    may_run_script: bool,
    pub(super) runs_script: bool,
    ran_edit: Option<u64>,
}

pub(super) struct Begun {
    pub row: MachineRow,
    pub generation: u64,
}

pub(super) enum Try {
    Begun(Begun),
    Joined(CancellationToken),
    Nothing,
}

struct ScriptToRun {
    script: String,
    one_at_a_time: Arc<Mutex<()>>,
    over: CancellationToken,
}

impl Entry {
    pub(super) fn end_attempt(&mut self) {
        if let Some(attempt) = self.attempt.take() {
            attempt.over.cancel();
        }
    }

    fn script_to_run(&mut self) -> Option<ScriptToRun> {
        let attempt = self.attempt.as_mut()?;
        if !attempt.may_run_script || attempt.ran_edit.is_some() {
            return None;
        }
        let script = self.script.clone()?;
        attempt.runs_script = true;
        attempt.ran_edit = Some(self.script_edits);
        let over = attempt.over.clone();
        self.script_error = None;
        Some(ScriptToRun {
            script,
            one_at_a_time: self.one_script.clone(),
            over,
        })
    }

    fn ran_this_script(&self) -> bool {
        let ran = self.attempt.as_ref().and_then(|a| a.ran_edit);
        ran == Some(self.script_edits)
    }
}

impl Inner {
    fn show_connecting(&self, entry: &mut Entry) {
        entry.state = MachineState::Connecting;
        entry.reason = None;
        entry.held_build = None;
        entry.warnings.clear();
        self.emit(entry);
    }

    fn fail(&self, entry: &mut Entry, e: OpenError) {
        let (reason, held, detail) = match e {
            OpenError::NotReached { reason, detail }
            | OpenError::Offline { reason, detail }
            | OpenError::NotChecked { reason, detail } => (reason, None, detail),
            OpenError::Unofficial { build, detail, .. } => {
                (Reason::Unofficial, Some(build), detail)
            }
            OpenError::Abandoned => return,
        };
        if entry.ran_this_script() {
            entry.script_failed_at = Some(Instant::now());
        }
        let is_shown = entry.attempt.as_ref().is_none_or(|a| a.is_shown);
        if !is_shown && entry.reason == Some(reason) {
            entry.end_attempt();
            return;
        }
        self.log.info(&format!(
            "Couldn't connect to machine {}: {detail}",
            entry.row.name
        ));
        drop(entry.go_offline(reason));
        entry.held_build = held;
        self.emit(entry);
    }
}

impl Machines {
    pub async fn reach(&self, id: &MachineId, by: Needs) -> bool {
        match self.begin(id, Cause::Needed(by)) {
            Try::Begun(begun) => self.carry_out(id, begun).await,
            Try::Joined(over) => over.cancelled().await,
            Try::Nothing => {}
        }
        let table = self.inner.table();
        let entry = table.entries.get(id);
        entry.is_some_and(|e| e.state == MachineState::Connected && e.compatible)
    }

    pub async fn connect(&self, id: &MachineId) {
        if let Try::Begun(begun) = self.begin(id, Cause::Connect) {
            self.carry_out(id, begun).await;
        }
    }

    async fn carry_out(&self, id: &MachineId, begun: Begun) {
        let (machines, id) = (self.clone(), id.clone());
        let steps = async move { machines.steps(&id, begun).await };
        let _ = tokio::spawn(steps).await;
    }

    pub(super) fn begin(&self, id: &MachineId, cause: Cause) -> Try {
        let mut table = self.inner.table();
        if table.is_closed {
            return Try::Nothing;
        }
        let generation = table.next_generation();
        let Some(entry) = table.entries.get_mut(id) else {
            return Try::Nothing;
        };
        let may_run_script = cause.may_run_script(entry);
        if let Some(attempt) = &mut entry.attempt {
            attempt.may_run_script |= may_run_script;
            let over = attempt.over.clone();
            if cause.is_shown() && !attempt.is_shown {
                attempt.is_shown = true;
                self.inner.show_connecting(entry);
            }
            return Try::Joined(over);
        }
        if entry.state != MachineState::Offline || !cause.tries_after(entry.reason) {
            return Try::Nothing;
        }
        entry.generation = generation;
        entry.attempt = Some(Attempt {
            over: CancellationToken::new(),
            is_shown: cause.is_shown(),
            may_run_script,
            runs_script: false,
            ran_edit: None,
        });
        if cause.is_shown() {
            self.inner.show_connecting(entry);
        }
        Try::Begun(Begun {
            row: entry.row.clone(),
            generation,
        })
    }

    pub(super) async fn steps(&self, id: &MachineId, begun: Begun) {
        let Begun { row, generation } = begun;
        let mut opened = self.open_directly(id, &row, generation).await;
        if let Err(e) = opened {
            let Some(to_run) = self.run_script_or_fail(id, generation, e.clone()) else {
                return;
            };
            opened = match self.run_script(id, &row.name, generation, to_run).await {
                true => self.open_directly(id, &row, generation).await,
                false => Err(e),
            };
        }
        match opened {
            Ok(opened) => self.attach_as(id, opened, Some(generation)).await,
            Err(e) => self.fail(id, generation, e),
        }
    }

    async fn open_directly(
        &self,
        id: &MachineId,
        row: &MachineRow,
        generation: u64,
    ) -> Result<super::Opened, OpenError> {
        let inner = Arc::clone(&self.inner);
        let wanted_id = id.clone();
        let wanted = move || inner.is_current(&wanted_id, generation);
        match pinned_of(row) {
            Ok(p) => self.open_while(&p, row, &wanted).await,
            Err(e) => Err(ssh_failed(e)),
        }
    }

    pub(super) fn fail(&self, id: &MachineId, generation: u64, e: OpenError) {
        let mut table = self.inner.table();
        if let Some(entry) = table.entries.get_mut(id)
            && entry.generation == generation
        {
            self.inner.fail(entry, e);
        }
    }

    fn run_script_or_fail(
        &self,
        id: &MachineId,
        generation: u64,
        e: OpenError,
    ) -> Option<ScriptToRun> {
        let mut table = self.inner.table();
        let entry = table.entries.get_mut(id)?;
        if entry.generation != generation {
            return None;
        }
        if let OpenError::NotReached { .. } = e
            && let Some(to_run) = entry.script_to_run()
        {
            self.inner.tell_script(entry);
            return Some(to_run);
        }
        self.inner.fail(entry, e);
        None
    }

    async fn run_script(
        &self,
        id: &MachineId,
        name: &str,
        generation: u64,
        to_run: ScriptToRun,
    ) -> bool {
        let _one = to_run.one_at_a_time.lock().await;
        let log = &self.inner.log;
        log.info(&format!("Running the connection script of machine {name}"));
        let result = tokio::select! {
            biased;
            () = to_run.over.cancelled() => return false,
            result = self.inner.script_runner.run(&to_run.script) => result,
        };
        let how = match result {
            Ok(()) => "succeeded",
            Err(_) => "failed",
        };
        log.info(&format!("The connection script of machine {name} {how}"));
        let is_ok = result.is_ok();
        self.script_ended(id, generation, result.err());
        is_ok
    }

    fn script_ended(&self, id: &MachineId, generation: u64, why: Option<String>) {
        let mut table = self.inner.table();
        let Some(entry) = table.entries.get_mut(id) else {
            return;
        };
        if entry.generation != generation {
            return;
        }
        if entry.ran_this_script() {
            entry.script_error = why.map(|why| mask_within(&why, ERROR_CHARS));
        }
        if let Some(attempt) = &mut entry.attempt {
            attempt.runs_script = false;
        }
        self.inner.tell_script(entry);
    }

    pub(super) async fn scripts_end(&self) {
        let scripts: Vec<Arc<Mutex<()>>> = {
            let table = self.inner.table();
            let entries = table.entries.values();
            entries.map(|entry| entry.one_script.clone()).collect()
        };
        for script in scripts {
            drop(script.lock().await);
        }
    }

    pub(crate) fn keep_reconnecting(&self, every: Duration, mut closing: watch::Receiver<bool>) {
        let machines = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = closing.wait_for(|closing| *closing) => return,
                    () = tokio::time::sleep(every) => machines.try_the_offline_ones(),
                }
            }
        });
    }

    fn try_the_offline_ones(&self) {
        let ids: Vec<MachineId> = self.inner.table().entries.keys().cloned().collect();
        for id in ids {
            let first_try = self.first_tries().get(&id).cloned();
            if first_try.is_some_and(|over| !over.is_cancelled()) {
                continue;
            }
            if let Try::Begun(begun) = self.begin(&id, Cause::Background) {
                let machines = self.clone();
                tokio::spawn(async move { machines.steps(&id, begun).await });
            }
        }
    }
}
