//! Updating a remote machine's hub (PRD-35, DESIGN-35 I3). The remote core updates itself: this
//! core asks it to through the machine's forward (`POST /api/hub/update` with the remote token)
//! and then asks how it stands every [`POLL_EVERY`] until the update has ended (ADR-35-2).
//!
//! The update stops the remote core and starts the new one, so for a while nothing answers
//! through the forward, and the new core may have a new token. None of that takes the machine
//! offline: those requests are only tried again. As at any other time, only the forward ending
//! (or `disconnect`) does; the update is then followed no more and gets no result here
//! (decision 19) until the machine is connected again: the remote core is then asked how it
//! stands. A `POST` that gets no answer is no result either: the remote may have started all
//! the same, the 202 lost with the connection ([`NO_ANSWER_FOR`]). There is no time limit
//! either. When the remote core stays silent for
//! [`QUIET_FOR`], its result file is read over SSH as well: a remote whose new and old version
//! both fail to start leaves its result only there.
//!
//! Once the update has ended, the steps through the forward run again (the version, the token and
//! the API may have changed), then `machine.state` goes out, then `machine.update`.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::time::Instant;

use super::remote::RemoteKind;
use super::{
    Entry, Inner, MachineId, MachineRow, MachineState, Machines, OpenError, Reason, pinned_of,
    rules, ssh_failed,
};
use crate::hub::UPDATE_PATH;
use crate::self_update::{ENDED_WITHOUT_RESULT, UpdateResult};

/// How often the remote is asked how its update stands.
pub const POLL_EVERY: Duration = Duration::from_secs(2);
/// How long the remote core may give no answer before its result file is read as well.
pub const QUIET_FOR: Duration = Duration::from_secs(30);
/// How often the result file is read while the remote core gives no answer.
pub const READ_FILE_EVERY: Duration = Duration::from_secs(10);
/// How long the update is asked after its `POST` got no answer before it counts as not asked
/// for. Longer than a lost connection takes to end the forward (the ssh keepalives give up
/// after about 12 s), so a machine lost meanwhile goes offline without a result.
pub const NO_ANSWER_FOR: Duration = Duration::from_secs(20);
/// One `POST` or `GET` of `/api/hub/update`.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The result when the update could not be asked for, or the machine was lost before it
/// started.
pub const LOST: &str = "Lost the connection to this machine.";

/// Why [`Machines::update`] did not start an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateRefused {
    NotFound,
    /// Offline or connecting.
    Offline,
    Running,
}

/// `data` of `machine.update`: the machine's id, then the result's fields.
pub(crate) fn update_data(id: &str, result: &UpdateResult) -> Value {
    let mut data = Map::new();
    data.insert("id".to_string(), Value::String(id.to_string()));
    if let Ok(Value::Object(fields)) = serde_json::to_value(result) {
        data.extend(fields);
    }
    Value::Object(data)
}

/// The remote's sign-in turned the token away: its core restarted with a new one.
fn token_refused(status: u16, body: &[u8]) -> bool {
    status == 401
        || (status == 403
            && serde_json::from_slice::<Value>(body)
                .is_ok_and(|v| v["error"]["code"] == "NO_PASSWORD"))
}

/// `error.message` of an error body.
fn error_message(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    value["error"]["message"].as_str().map(str::to_string)
}

/// How the update is reached now; read again for every request, as the token may change.
pub(super) struct Reach {
    pub row: MachineRow,
    pub generation: u64,
    pub local_port: u16,
    pub remote_port: u16,
    pub host: String,
    pub token: String,
    #[cfg(feature = "test-hooks")]
    pub for_test: bool,
}

impl Reach {
    fn of(entry: &Entry) -> Option<Reach> {
        let link = entry.link.as_ref()?;
        Some(Reach {
            row: entry.row.clone(),
            generation: entry.generation,
            local_port: link.local_port,
            remote_port: link.remote_port,
            host: link.host.clone(),
            token: link.token.clone(),
            #[cfg(feature = "test-hooks")]
            for_test: entry.for_test,
        })
    }
}

/// How following an update ended.
enum Ended {
    /// The remote core said: the steps through the forward run again before it goes out.
    Answered(UpdateResult),
    /// Not started, or vanished: it goes out as it is.
    Plain(UpdateResult),
    /// Read from the result file while the remote core gives no answer: the machine goes
    /// offline (`start_failed`) before it goes out.
    FromFile(UpdateResult),
}

/// What the steps through the forward read again; `None` keeps what the machine has.
pub(super) struct Reread {
    pub token: Option<String>,
    pub warnings: Option<Vec<Value>>,
    pub api: u32,
    pub version: String,
    pub features: Vec<String>,
    pub hub_id: Option<String>,
}

impl Inner {
    /// Called with the table locked, as [`Inner::emit`] is.
    fn emit_update(&self, id: &str, result: &UpdateResult) {
        (self.publish)("machine.update", update_data(id, result));
    }

    /// Whether the update begun under the connection `generation` is still followed.
    fn following(&self, id: &str, generation: u64) -> bool {
        self.table().entries.get(id).is_some_and(|e| {
            e.generation == generation && e.update.as_ref() == Some(&UpdateResult::Running)
        })
    }

    fn reach(&self, id: &str, generation: u64) -> Option<Reach> {
        let table = self.table();
        let entry = table.entries.get(id)?;
        if entry.generation != generation || entry.update.as_ref() != Some(&UpdateResult::Running) {
            return None;
        }
        Reach::of(entry)
    }

    /// How a connected machine whose hub does not update is reached now.
    pub(super) fn connected_reach(&self, id: &str) -> Option<Reach> {
        let table = self.table();
        let entry = table.entries.get(id)?;
        if !Self::not_updating_entry(entry, entry.generation) {
            return None;
        }
        Reach::of(entry)
    }

    /// Whether the connection `generation` is still the machine's, its hub does not update, and
    /// reread `ticket` is the machine's last.
    pub(super) fn latest_reread(&self, id: &str, generation: u64, ticket: u64) -> bool {
        self.table()
            .entries
            .get(id)
            .is_some_and(|e| Self::not_updating_entry(e, generation) && e.rereads == ticket)
    }

    /// Whether the connection `generation` is still the machine's, and its hub does not update.
    pub(super) fn not_updating_entry(entry: &Entry, generation: u64) -> bool {
        entry.generation == generation
            && entry.state == MachineState::Connected
            && entry.link.is_some()
            && entry.update != Some(UpdateResult::Running)
    }
}

impl Machines {
    /// Starts updating the remote hub of a connected machine, compatible or not, and follows it
    /// in the background: `machine.update` says `running` now and the result later.
    pub fn update(&self, id: &MachineId) -> Result<(), UpdateRefused> {
        let generation = {
            let mut table = self.inner.table();
            let entry = table.entries.get_mut(id).ok_or(UpdateRefused::NotFound)?;
            if entry.update == Some(UpdateResult::Running) {
                return Err(UpdateRefused::Running);
            }
            if entry.state != MachineState::Connected || entry.link.is_none() {
                return Err(UpdateRefused::Offline);
            }
            entry.update = Some(UpdateResult::Running);
            self.inner.emit_update(id, &UpdateResult::Running);
            entry.generation
        };
        let machines = self.clone();
        let id = id.clone();
        tokio::spawn(async move { machines.follow_update(&id, generation).await });
        Ok(())
    }

    /// How the machine's last update stands: `Running`, its result, or `None` (no update since
    /// it was added or this core started, or the connection was lost while it ran).
    pub fn update_of(&self, id: &MachineId) -> Option<UpdateResult> {
        self.inner
            .table()
            .entries
            .get(id)
            .and_then(|e| e.update.clone())
    }

    pub fn is_updating(&self, id: &MachineId) -> bool {
        self.inner
            .table()
            .entries
            .get(id)
            .is_some_and(|e| e.update == Some(UpdateResult::Running))
    }

    async fn follow_update(&self, id: &MachineId, generation: u64) {
        let ended = match self.start_update(id, generation).await {
            Some(Ok(())) => self.poll_update(id, generation).await,
            Some(Err(result)) => Some(Ended::Plain(result)),
            None => None,
        };
        self.end_update(id, generation, ended).await;
    }

    /// The machine connected again after losing a running update ([`Entry::update_lost`]):
    /// the remote core says how its update stands, in the background. One still running is
    /// followed again; one that ended gets its result; when the remote core knows of none
    /// (started since, or never reached), the machine stays without one. The result file is
    /// not read: the core that took the result over deleted it.
    pub(super) fn pick_up_lost_update(&self, id: &MachineId) {
        let generation = {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            if !entry.update_lost || !Inner::not_updating_entry(entry, entry.generation) {
                return;
            }
            entry.update_lost = false;
            entry.generation
        };
        let machines = self.clone();
        let id = id.clone();
        tokio::spawn(async move { machines.ask_lost_update(&id, generation).await });
    }

    async fn ask_lost_update(&self, id: &MachineId, generation: u64) {
        let mut refreshed = false;
        let result = loop {
            let Some(reach) = self.inner.connected_reach(id) else {
                return;
            };
            if reach.generation != generation {
                return;
            }
            let answer = self
                .inner
                .remote
                .get(
                    reach.local_port,
                    &reach.host,
                    UPDATE_PATH,
                    Some(&reach.token),
                    REQUEST_TIMEOUT,
                )
                .await;
            match answer {
                Ok((200, body)) => match serde_json::from_slice::<Option<UpdateResult>>(&body) {
                    Ok(Some(result)) => break result,
                    _ => return,
                },
                Ok((status, body)) if token_refused(status, &body) && !refreshed => {
                    refreshed = true;
                    if !self.refresh_token(id).await {
                        return;
                    }
                }
                _ => return,
            }
        };
        let running = result == UpdateResult::Running;
        {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            // An update begun meanwhile has a result of its own.
            if !Inner::not_updating_entry(entry, generation) || entry.update.is_some() {
                return;
            }
            entry.update = Some(result.clone());
            self.inner.emit_update(id, &result);
        }
        if running {
            let ended = self.poll_update(id, generation).await;
            self.end_update(id, generation, ended).await;
        }
    }

    async fn end_update(&self, id: &MachineId, generation: u64, ended: Option<Ended>) {
        match ended {
            None => {}
            Some(Ended::Plain(result)) => {
                let mut table = self.inner.table();
                if let Some(entry) = table.entries.get_mut(id)
                    && entry.generation == generation
                    && entry.update == Some(UpdateResult::Running)
                {
                    entry.update = Some(result.clone());
                    self.inner.emit_update(id, &result);
                }
            }
            Some(Ended::Answered(result)) => self.after_update(id, generation, result).await,
            Some(Ended::FromFile(result)) => {
                self.end_offline(id, generation, result, Reason::StartFailed, None)
                    .await;
            }
        }
    }

    /// `POST /api/hub/update`: `Ok` once the remote said it started; `Err` the result when it
    /// did not; `None` when the update is followed no more.
    async fn start_update(
        &self,
        id: &MachineId,
        generation: u64,
    ) -> Option<Result<(), UpdateResult>> {
        let mut refreshed = false;
        loop {
            let reach = self.inner.reach(id, generation)?;
            let answer = self
                .inner
                .remote
                .post(
                    reach.local_port,
                    &reach.host,
                    UPDATE_PATH,
                    Some(&reach.token),
                    REQUEST_TIMEOUT,
                )
                .await;
            if !self.inner.following(id, generation) {
                return None;
            }
            let detail = match answer {
                Ok((202, _)) => return Some(Ok(())),
                // 502 is what a remote of 0.13.0 or older answers for 424.
                Ok((409 | 424 | 502, body)) if error_message(&body).is_some() => {
                    let message = error_message(&body).unwrap_or_default();
                    return Some(Err(UpdateResult::failed(message)));
                }
                Ok((status, body)) if token_refused(status, &body) && !refreshed => {
                    refreshed = true;
                    if self.refresh_token(id).await {
                        continue;
                    }
                    format!("answered {status}, and its token could not be read again")
                }
                // A hub older than `/api/hub/update` answers 404 and lands here too, on purpose:
                // remote machines came in the same release as this route, and adding a machine
                // installs a hub that has it, so no machine is told apart as too old.
                Ok((status, _)) => format!("answered {status}"),
                Err(e) => match self.after_no_answer(id, generation).await? {
                    true => return Some(Ok(())),
                    false => e,
                },
            };
            self.inner.log.info(&format!(
                "Couldn't start updating machine {}: POST {UPDATE_PATH}: {detail}",
                reach.row.name
            ));
            return Some(Err(UpdateResult::failed(LOST)));
        }
    }

    /// The `POST` got no answer: the remote may have started the update all the same, its answer
    /// lost with the connection. Asks how the update stands every [`POLL_EVERY`] for up to
    /// [`NO_ANSWER_FOR`]: `Some(true)` once the remote says it runs; `None` when the machine was
    /// lost meanwhile (no result, decision 19); `Some(false)` when it stays connected and the
    /// remote does not say so (the update was not asked for).
    async fn after_no_answer(&self, id: &MachineId, generation: u64) -> Option<bool> {
        let until = Instant::now() + NO_ANSWER_FOR;
        while Instant::now() < until {
            tokio::time::sleep(POLL_EVERY).await;
            let reach = self.inner.reach(id, generation)?;
            let answer = self
                .inner
                .remote
                .get(
                    reach.local_port,
                    &reach.host,
                    UPDATE_PATH,
                    Some(&reach.token),
                    REQUEST_TIMEOUT,
                )
                .await;
            if !self.inner.following(id, generation) {
                return None;
            }
            match answer {
                Ok((200, body)) => {
                    let running = serde_json::from_slice::<Option<UpdateResult>>(&body)
                        .is_ok_and(|r| r == Some(UpdateResult::Running));
                    return Some(running);
                }
                Ok((status, body)) if token_refused(status, &body) => {
                    self.refresh_token(id).await;
                }
                _ => {}
            }
        }
        Some(false)
    }

    /// Asks how the update stands until it has ended; `None` when it is followed no more.
    async fn poll_update(&self, id: &MachineId, generation: u64) -> Option<Ended> {
        let mut read_file_at = Instant::now() + QUIET_FOR;
        loop {
            tokio::time::sleep(POLL_EVERY).await;
            let reach = self.inner.reach(id, generation)?;
            let answer = self
                .inner
                .remote
                .get(
                    reach.local_port,
                    &reach.host,
                    UPDATE_PATH,
                    Some(&reach.token),
                    REQUEST_TIMEOUT,
                )
                .await;
            if !self.inner.following(id, generation) {
                return None;
            }
            // A 502 is the remote core going away mid-request, not an answer.
            let answered = match answer {
                Ok((200, body)) => match serde_json::from_slice::<Option<UpdateResult>>(&body) {
                    Ok(Some(UpdateResult::Running)) | Err(_) => true,
                    Ok(Some(result)) => return Some(Ended::Answered(result)),
                    // The core that answers took over from the one before it and found no
                    // result: the update vanished.
                    Ok(None) => {
                        return Some(Ended::Plain(UpdateResult::failed(ENDED_WITHOUT_RESULT)));
                    }
                },
                Ok((status, body)) if token_refused(status, &body) => {
                    self.refresh_token(id).await;
                    true
                }
                Ok((502, _)) | Err(_) => false,
                Ok(_) => true,
            };
            let now = Instant::now();
            if answered {
                read_file_at = now + QUIET_FOR;
            } else if now >= read_file_at {
                read_file_at = now + READ_FILE_EVERY;
                let read = self.read_result_file(&reach).await;
                if !self.inner.following(id, generation) {
                    return None;
                }
                if let Some(result) = read {
                    return Some(Ended::FromFile(result));
                }
            }
        }
    }

    /// The update's result as the remote's result file holds it; `None` while it runs, without
    /// a file, or with one that cannot be read. A `running` file is not checked against its pid:
    /// with the remote core silent, nothing here can tell whether the update still runs.
    async fn read_result_file(&self, reach: &Reach) -> Option<UpdateResult> {
        #[cfg(feature = "test-hooks")]
        if reach.for_test {
            return None;
        }
        let p = pinned_of(&reach.row).ok()?;
        let cmd = RemoteKind::of(&reach.row.os).update_result();
        let out = self.inner.remote.exec(&p, &cmd).await.ok()?;
        if out.code != 0 {
            return None;
        }
        let text = out.stdout.trim().trim_start_matches('\u{feff}');
        match serde_json::from_str::<UpdateResult>(text).ok()? {
            UpdateResult::Running => None,
            result => Some(result),
        }
    }

    /// The remote core answered with the update's result: the steps through the forward run
    /// again before it goes out. When they fail, the machine goes offline first.
    async fn after_update(&self, id: &MachineId, generation: u64, result: UpdateResult) {
        let Some(reach) = self.inner.reach(id, generation) else {
            return;
        };
        let inner = Arc::clone(&self.inner);
        let wanted_id = id.clone();
        let wanted = move || inner.following(&wanted_id, generation);
        match self.reread(&reach, &wanted).await {
            Ok(reread) => {
                let mut table = self.inner.table();
                let Some(entry) = table.entries.get_mut(id) else {
                    return;
                };
                if entry.generation != generation || entry.update != Some(UpdateResult::Running) {
                    return;
                }
                if let (Some(token), Some(link)) = (reread.token, entry.link.as_mut()) {
                    link.token = token;
                }
                if let Some(warnings) = reread.warnings {
                    entry.warnings = warnings;
                }
                entry.compatible = rules::compatible(reread.api);
                entry.remote_version = Some(reread.version);
                entry.remote_api = Some(reread.api);
                entry.features = reread.features;
                entry.update = Some(result.clone());
                self.inner.emit(entry);
                self.inner.emit_update(id, &result);
            }
            Err(OpenError::Abandoned) => {}
            Err(
                OpenError::Offline { reason, detail } | OpenError::NotChecked { reason, detail },
            ) => {
                self.inner.log.info(&format!(
                    "Couldn't connect to machine {} again after its update: {detail}",
                    reach.row.name
                ));
                self.end_offline(id, generation, result, reason, None).await;
            }
            Err(OpenError::Unofficial { build, detail, .. }) => {
                self.inner.log.info(&format!(
                    "Machine {} goes offline after its update: {detail}",
                    reach.row.name
                ));
                self.end_offline(id, generation, result, Reason::Unofficial, Some(build))
                    .await;
            }
        }
    }

    /// The steps through the open forward again.
    pub(super) async fn reread(
        &self,
        reach: &Reach,
        wanted: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Reread, OpenError> {
        #[cfg(feature = "test-hooks")]
        if reach.for_test {
            return self
                .reread_for_test(reach.local_port, &reach.host, &reach.token, wanted)
                .await;
        }
        let p = pinned_of(&reach.row).map_err(ssh_failed)?;
        let through = self
            .through(&p, &reach.row, reach.remote_port, reach.local_port, wanted)
            .await?;
        Ok(Reread {
            token: Some(through.token),
            warnings: Some(through.warnings),
            api: through.api,
            version: through.version,
            features: through.features,
            hub_id: through.status.hub_id,
        })
    }

    /// The update has `result`, and the machine goes offline for `reason` before it goes out.
    async fn end_offline(
        &self,
        id: &MachineId,
        generation: u64,
        result: UpdateResult,
        reason: Reason,
        held: Option<String>,
    ) {
        {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            if entry.generation != generation || entry.update != Some(UpdateResult::Running) {
                return;
            }
            // Set first: going offline forgets an update that still runs.
            entry.update = Some(result.clone());
        }
        self.take_offline(id, reason, held).await;
        self.inner.emit_update(id, &result);
    }
}
