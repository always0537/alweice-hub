use std::sync::Arc;
use std::time::Duration;

use rusqlite::params;
use serde_json::{Map, Value};
use tokio::time::Instant;

use super::remote::RemoteKind;
use super::{
    Entry, Inner, MachineId, MachineRow, MachineState, Machines, OpenError, Reason, pinned_of,
    rules, ssh_failed,
};
use crate::hub::{GENTLE_UPDATE, UPDATE_CANCEL_PATH, UPDATE_NOW_PATH, UPDATE_PATH};
use crate::self_update::{Button, ENDED_WITHOUT_RESULT, UpdateResult};

pub const POLL_EVERY: Duration = Duration::from_secs(2);
pub const QUIET_FOR: Duration = Duration::from_secs(30);
pub const READ_FILE_EVERY: Duration = Duration::from_secs(10);
/// Longer than a lost connection takes to end the forward: the ssh keepalives give up after
/// about 12 s.
pub const NO_ANSWER_FOR: Duration = Duration::from_secs(20);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub const LOST: &str = "Lost the connection to this machine.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateRefused {
    NotFound,
    Offline,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotPressed {
    NotFound,
    Offline,
    NotWaiting,
    Updating(String),
    NoAnswer,
}

pub(crate) fn update_data(id: &str, result: &UpdateResult) -> Value {
    let mut data = Map::new();
    data.insert("id".to_string(), Value::String(id.to_string()));
    if let Ok(Value::Object(fields)) = serde_json::to_value(result) {
        data.extend(fields);
    }
    Value::Object(data)
}

fn token_refused(status: u16, body: &[u8]) -> bool {
    status == 401
        || (status == 403
            && serde_json::from_slice::<Value>(body)
                .is_ok_and(|v| v["error"]["code"] == "NO_PASSWORD"))
}

fn error_text(body: &[u8], field: &str) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    value["error"][field].as_str().map(str::to_string)
}

fn error_message(body: &[u8]) -> Option<String> {
    error_text(body, "message")
}

fn refused_by_the_remote(body: &[u8]) -> NotPressed {
    match (error_text(body, "code"), error_message(body)) {
        (Some(code), Some(message)) if code == "UPDATE_RUNNING" => NotPressed::Updating(message),
        _ => NotPressed::NotWaiting,
    }
}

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

enum Ended {
    Answered(Option<UpdateResult>),
    Plain(UpdateResult),
    FromFile(UpdateResult),
    Silent,
}

pub(super) struct Reread {
    pub token: Option<String>,
    pub warnings: Option<Vec<Value>>,
    pub api: u32,
    pub version: String,
    pub features: Vec<String>,
    pub hub_id: Option<String>,
}

impl Inner {
    pub(super) fn emit_update(&self, id: &str, result: &UpdateResult) {
        (self.publish)("machine.update", update_data(id, result));
        self.changes.send_replace(());
    }

    fn following(&self, id: &str, generation: u64) -> bool {
        self.table()
            .entries
            .get(id)
            .is_some_and(|e| e.generation == generation && e.is_followed())
    }

    fn is_installing(&self, id: &str) -> bool {
        let table = self.table();
        table.entries.get(id).is_some_and(Entry::is_installing)
    }

    fn show_update(&self, id: &str, generation: u64, update: UpdateResult) -> bool {
        let mut table = self.table();
        let Some(entry) = table.entries.get_mut(id) else {
            return false;
        };
        if entry.generation != generation || !entry.is_followed() {
            return false;
        }
        if entry.update.as_ref() != Some(&update) {
            self.emit_update(id, &update);
            entry.update = Some(update);
        }
        true
    }

    fn reach_to_press(&self, id: &str) -> Result<Reach, NotPressed> {
        let table = self.table();
        let entry = table.entries.get(id).ok_or(NotPressed::NotFound)?;
        if entry.state != MachineState::Connected {
            return Err(NotPressed::Offline);
        }
        let reach = Reach::of(entry).ok_or(NotPressed::Offline)?;
        match entry.update {
            Some(UpdateResult::Waiting(_)) => Ok(reach),
            _ => Err(NotPressed::NotWaiting),
        }
    }

    fn reach(&self, id: &str, generation: u64) -> Option<Reach> {
        let table = self.table();
        let entry = table.entries.get(id)?;
        if entry.generation != generation || !entry.is_followed() {
            return None;
        }
        Reach::of(entry)
    }

    pub(super) fn connected_reach(&self, id: &str) -> Option<Reach> {
        let table = self.table();
        let entry = table.entries.get(id)?;
        if !Self::not_updating_entry(entry, entry.generation) {
            return None;
        }
        Reach::of(entry)
    }

    pub(super) fn latest_reread(&self, id: &str, generation: u64, ticket: u64) -> bool {
        self.table()
            .entries
            .get(id)
            .is_some_and(|e| Self::not_updating_entry(e, generation) && e.rereads == ticket)
    }

    pub(super) fn not_updating_entry(entry: &Entry, generation: u64) -> bool {
        entry.generation == generation
            && entry.state == MachineState::Connected
            && entry.link.is_some()
            && !entry.is_installing()
    }
}

impl Machines {
    pub fn update(&self, id: &MachineId) -> Result<(), UpdateRefused> {
        let generation = {
            let mut table = self.inner.table();
            let entry = table.entries.get_mut(id).ok_or(UpdateRefused::NotFound)?;
            if entry.is_followed() {
                return Err(UpdateRefused::Running);
            }
            if entry.state != MachineState::Connected || entry.link.is_none() {
                return Err(UpdateRefused::Offline);
            }
            let first = if entry.features.iter().any(|f| f == GENTLE_UPDATE) {
                UpdateResult::PREPARING
            } else {
                UpdateResult::INSTALLING
            };
            self.inner.emit_update(id, &first);
            entry.update = Some(first);
            entry.generation
        };
        let machines = self.clone();
        let id = id.clone();
        tokio::spawn(async move { machines.follow_update(&id, generation).await });
        Ok(())
    }

    pub(crate) fn update_canceled(&self, id: &MachineId) {
        let mut table = self.inner.table();
        if let Some(entry) = table.entries.get_mut(id)
            && !entry.is_followed()
        {
            entry.update = Some(UpdateResult::Canceled);
            self.inner.emit_update(id, &UpdateResult::Canceled);
        }
    }

    pub(crate) fn forget_result(&self, id: &MachineId) {
        let mut table = self.inner.table();
        if let Some(entry) = table.entries.get_mut(id)
            && !entry.is_followed()
        {
            entry.update = None;
        }
    }

    pub(crate) async fn press(&self, id: &MachineId, button: Button) -> Result<(), NotPressed> {
        let path = match button {
            Button::Now => UPDATE_NOW_PATH,
            Button::Cancel => UPDATE_CANCEL_PATH,
        };
        let mut refreshed = false;
        loop {
            let reach = self.inner.reach_to_press(id)?;
            let answer = self
                .inner
                .remote
                .post(
                    reach.local_port,
                    &reach.host,
                    path,
                    Some(&reach.token),
                    REQUEST_TIMEOUT,
                )
                .await;
            let detail = match answer {
                Ok((202, _)) => return Ok(()),
                Ok((409, body)) => return Err(refused_by_the_remote(&body)),
                Ok((status, body)) if token_refused(status, &body) && !refreshed => {
                    refreshed = true;
                    if self.refresh_token(id).await {
                        continue;
                    }
                    format!("answered {status}, and its token could not be read again")
                }
                Ok((status, _)) => format!("answered {status}"),
                Err(e) => e,
            };
            self.inner.log.info(&format!(
                "Machine {} may not have got POST {path}: {detail}",
                reach.row.name
            ));
            return Err(NotPressed::NoAnswer);
        }
    }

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
            .is_some_and(Entry::is_installing)
    }

    pub fn is_followed(&self, id: &MachineId) -> bool {
        self.inner
            .table()
            .entries
            .get(id)
            .is_some_and(Entry::is_followed)
    }

    async fn follow_update(&self, id: &MachineId, generation: u64) {
        let ended = match self.start_update(id, generation).await {
            Some(Ok(())) => {
                self.note_that_it_is_followed(id).await;
                self.poll_update(id, generation).await
            }
            Some(Err(result)) => Some(Ended::Plain(result)),
            None => None,
        };
        self.end_update(id, generation, ended).await;
    }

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
        let mut is_restarted = false;
        let found = loop {
            if let Some(found) = self.result_there(id, generation).await {
                break found;
            }
            if !self.asks_again(id, generation) {
                return;
            }
            is_restarted = true;
            tokio::time::sleep(POLL_EVERY).await;
        };
        let Some(result) = found else {
            return self.follow_no_more(id, None).await;
        };
        let running = result.is_followed();
        {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            if !Inner::not_updating_entry(entry, generation) || entry.update.is_some() {
                return;
            }
            let shown = match is_restarted && !running {
                true => UpdateResult::INSTALLING,
                false => result.clone(),
            };
            self.inner.emit_update(id, &shown);
            entry.update = Some(shown);
        }
        if running {
            let ended = self.poll_update(id, generation).await;
            self.end_update(id, generation, ended).await;
        } else if is_restarted {
            let ended = Ended::Answered(Some(result));
            self.end_update(id, generation, Some(ended)).await;
        } else {
            self.follow_no_more(id, Some(&result)).await;
        }
    }

    async fn result_there(&self, id: &MachineId, generation: u64) -> Option<Option<UpdateResult>> {
        let mut refreshed = false;
        loop {
            let reach = self.inner.connected_reach(id)?;
            if reach.generation != generation {
                return None;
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
                Ok((200, body)) => return serde_json::from_slice(&body).ok(),
                Ok((status, body)) if token_refused(status, &body) && !refreshed => {
                    refreshed = true;
                    if !self.refresh_token(id).await {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }

    fn asks_again(&self, id: &MachineId, generation: u64) -> bool {
        let is_connected_anew = {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return false;
            };
            if Inner::not_updating_entry(entry, generation) && entry.update.is_none() {
                return true;
            }
            entry.update_lost = entry.update.is_none();
            entry.generation != generation
        };
        if is_connected_anew {
            self.pick_up_lost_update(id);
        }
        false
    }

    async fn end_update(&self, id: &MachineId, generation: u64, ended: Option<Ended>) {
        let has_ended = match ended {
            None => return,
            Some(Ended::Silent) => {
                if self.inner.following(id, generation) {
                    self.take_offline(id, Reason::Disconnected, None).await;
                }
                return;
            }
            Some(Ended::Plain(result)) => {
                let is_shown = self.inner.show_update(id, generation, result.clone());
                is_shown.then_some(Some(result))
            }
            Some(Ended::Answered(result)) => {
                let is_shown = self.after_update(id, generation, result.clone()).await;
                is_shown.then_some(result)
            }
            Some(Ended::FromFile(result)) => {
                let result = Some(result);
                let is_shown = self
                    .end_offline(id, generation, result.clone(), Reason::StartFailed, None)
                    .await;
                is_shown.then_some(result)
            }
        };
        if let Some(result) = has_ended {
            self.follow_no_more(id, result.as_ref()).await;
        }
    }

    async fn follow_no_more(&self, id: &MachineId, result: Option<&UpdateResult>) {
        let machine = id.clone();
        let forgotten = self.inner.db.call(move |conn| {
            conn.execute(
                "DELETE FROM machine_updates WHERE machine_id = ?1",
                [machine],
            )
        });
        if let Err(e) = forgotten.await {
            self.inner
                .log
                .error(&format!("Couldn't forget the update of machine {id}: {e}"));
            return;
        }
        if let Some(result) = result {
            self.tell_how_it_ended(id, result);
        }
    }

    pub(crate) fn tell_how_it_ended(&self, id: &MachineId, result: &UpdateResult) {
        if let Some(row) = self.row(id) {
            (self.inner.update_ended)(&row, result);
        }
    }

    async fn note_that_it_is_followed(&self, id: &MachineId) {
        let (machine, now) = (id.clone(), self.inner.clock.now());
        let noted = self.inner.db.call(move |conn| {
            conn.execute(
                "INSERT OR REPLACE INTO machine_updates (machine_id, started_at)
                 SELECT id, ?2 FROM machines WHERE id = ?1",
                params![machine, now],
            )
        });
        if let Err(e) = noted.await {
            self.inner.log.error(&format!(
                "The update of machine {id} is not followed after a restart: {e}"
            ));
        }
    }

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
                        .is_ok_and(|r| r.is_some_and(|r| r.is_followed()));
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
            let answered = match answer {
                Ok((200, body)) => match serde_json::from_slice::<Option<UpdateResult>>(&body) {
                    Ok(Some(running)) if running.is_followed() => {
                        self.inner.show_update(id, generation, running);
                        true
                    }
                    Err(_) => true,
                    Ok(Some(UpdateResult::Canceled)) => {
                        return Some(Ended::Plain(UpdateResult::Canceled));
                    }
                    Ok(None) if self.inner.is_installing(id) => {
                        return Some(Ended::Plain(UpdateResult::failed(ENDED_WITHOUT_RESULT)));
                    }
                    Ok(result) => return Some(Ended::Answered(result)),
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
                match read {
                    Some(result) if !result.is_followed() => {
                        return Some(Ended::FromFile(result));
                    }
                    Some(installing) if installing.is_installing() => {
                        self.inner.show_update(id, generation, installing);
                    }
                    _ if self.inner.is_installing(id) => {}
                    _ => return Some(Ended::Silent),
                }
            }
        }
    }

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
        serde_json::from_str(text).ok()
    }

    async fn after_update(
        &self,
        id: &MachineId,
        generation: u64,
        result: Option<UpdateResult>,
    ) -> bool {
        let Some(reach) = self.inner.reach(id, generation) else {
            return false;
        };
        let inner = Arc::clone(&self.inner);
        let wanted_id = id.clone();
        let wanted = move || inner.following(&wanted_id, generation);
        match self.reread(&reach, &wanted).await {
            Ok(reread) => {
                let mut table = self.inner.table();
                let Some(entry) = table.entries.get_mut(id) else {
                    return false;
                };
                if entry.generation != generation || !entry.is_followed() {
                    return false;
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
                entry.update.clone_from(&result);
                self.inner.emit(entry);
                if let Some(result) = result {
                    self.inner.emit_update(id, &result);
                }
                true
            }
            Err(OpenError::Abandoned) => false,
            Err(
                OpenError::NotReached { reason, detail }
                | OpenError::Offline { reason, detail }
                | OpenError::NotChecked { reason, detail },
            ) => {
                self.inner.log.info(&format!(
                    "Couldn't connect to machine {} again after its update: {detail}",
                    reach.row.name
                ));
                self.end_offline(id, generation, result, reason, None).await
            }
            Err(OpenError::Unofficial { build, detail, .. }) => {
                self.inner.log.info(&format!(
                    "Machine {} goes offline after its update: {detail}",
                    reach.row.name
                ));
                self.end_offline(id, generation, result, Reason::Unofficial, Some(build))
                    .await
            }
        }
    }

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

    async fn end_offline(
        &self,
        id: &MachineId,
        generation: u64,
        result: Option<UpdateResult>,
        reason: Reason,
        held: Option<String>,
    ) -> bool {
        {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return false;
            };
            if entry.generation != generation || !entry.is_followed() {
                return false;
            }
            entry.update.clone_from(&result);
        }
        self.take_offline(id, reason, held).await;
        if let Some(result) = result {
            self.inner.emit_update(id, &result);
        }
        true
    }
}
