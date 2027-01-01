use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hub_agent_base::session::{BackgroundKind, HubEvent, HubNews};
use hub_base::stop::{NO_RETURN_FILE, StopReason};
use hub_live::caller::Owner;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::actor::{number_of, shown};
use super::live::{EndedBy, EndedInfo, Entry, Handle, Live, StartGuard, StartedAgain};
use super::runs::RunEnd;
use crate::quotas::Quotas;

use super::{Queued, SessionError, SessionState, Sessions, db};

mod table;

use table::{Row, Taken, WriteState};

const WRITE_LIMIT: Duration = Duration::from_secs(1);
const AT_ONCE: usize = 4;
const LOOK_AT_THE_INSTALL_EVERY: Duration = Duration::from_millis(200);

pub type Installing = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Settings {
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Settings {
    pub(super) fn follow(&mut self, before: &Settings, now: &Settings) {
        for (wanted, before, now) in [
            (&mut self.mode, &before.mode, &now.mode),
            (&mut self.model, &before.model, &now.model),
            (&mut self.effort, &before.effort, &now.effort),
        ] {
            if before != now {
                wanted.clone_from(now);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnNoteKind {
    Mode,
    Model,
    Effort,
    Quota,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReturnNote {
    pub kind: ReturnNoteKind,
    pub name: String,
    pub why: String,
}

impl ReturnNote {
    pub(super) fn of_the_quota() -> ReturnNote {
        ReturnNote {
            kind: ReturnNoteKind::Quota,
            name: String::new(),
            why: SessionError::QuotaPaused.to_string(),
        }
    }

    pub(super) fn why(error: &SessionError) -> String {
        match error {
            SessionError::UnknownMode
            | SessionError::UnknownModel
            | SessionError::UnknownEffort => "Not offered now".to_string(),
            other => other.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Unfinished {
    pub go_on: bool,
    pub schedules: bool,
    pub unanswered: bool,
}

pub(super) struct Returning {
    pub agent_id: String,
    pub owner: Owner,
    pub event: StopReason,
    pub from_version: String,
    pub unfinished: Unfinished,
    pub settings: Settings,
    pub unsaid: bool,
    pub extra: Option<i64>,
    pub unread: Vec<Queued>,
    pub sent_since: Vec<Queued>,
    pub over: watch::Sender<()>,
}

pub(super) struct Parked {
    pub id: String,
    pub done: watch::Sender<()>,
}

impl Returning {
    pub(super) fn news(&self, version: &str) -> Option<HubNews> {
        let Unfinished {
            go_on,
            schedules,
            unanswered,
        } = self.unfinished;
        if !go_on && !schedules {
            return None;
        }
        let event = match self.event {
            StopReason::Restart => HubEvent::Restarted,
            StopReason::Update if self.from_version == version => HubEvent::NotUpdated,
            StopReason::Update => HubEvent::Updated {
                version: version.to_string(),
            },
        };
        Some(HubNews {
            event,
            schedules,
            unanswered: go_on && unanswered,
            idle: !go_on,
        })
    }

    pub(super) fn messages(&self) -> impl Iterator<Item = &Queued> {
        self.unread.iter().chain(&self.sent_since)
    }
}

impl Handle {
    fn settings_to_keep(&self) -> Settings {
        let before = self.not_told_yet.as_ref().map(|(_, settings)| settings);
        before.unwrap_or(&self.settings).clone()
    }

    pub(super) fn has_to_be_told(&mut self) {
        let unfinished = Unfinished {
            go_on: true,
            ..self.unfinished()
        };
        self.not_told_yet = Some((unfinished, self.settings_to_keep()));
    }

    fn unfinished(&self) -> Unfinished {
        if let Some((unfinished, _)) = self.not_told_yet {
            return unfinished;
        }
        Unfinished {
            go_on: self.has_to_go_on(),
            schedules: self
                .background
                .iter()
                .any(|item| item.kind == BackgroundKind::Scheduled),
            unanswered: self.state == SessionState::Waiting,
        }
    }
}

impl Entry {
    fn to_return(&self, event: StopReason, from_version: &str) -> Option<Returning> {
        let nothing_done_yet = |agent_id: &str, owner: &Owner| Returning {
            agent_id: agent_id.to_string(),
            owner: owner.clone(),
            event,
            from_version: from_version.to_string(),
            unfinished: Unfinished::default(),
            settings: Settings::default(),
            unsaid: false,
            extra: None,
            unread: Vec::new(),
            sent_since: Vec::new(),
            over: watch::Sender::default(),
        };
        match self {
            Entry::Running(handle) if !handle.ending => Some(Returning {
                unfinished: handle.unfinished(),
                settings: handle.settings_to_keep(),
                unsaid: handle.unsaid,
                unread: handle.unread.clone(),
                ..nothing_done_yet(&handle.agent_id, &handle.owner)
            }),
            Entry::Starting {
                agent_id,
                owner,
                in_list: true,
                ..
            } => Some(nothing_done_yet(agent_id, owner)),
            Entry::Running(_) | Entry::Starting { .. } => None,
        }
    }
}

impl Live {
    fn keep_the_open_ones(&mut self, event: StopReason, version: &str, quotas: &Quotas) {
        self.drop_the_parked();
        let entries = &self.entries;
        self.returning.retain(
            |id, _| !matches!(entries.get(id), Some(Entry::Running(handle)) if handle.ending),
        );
        for returning in self.returning.values_mut() {
            returning.event = event;
        }
        for (id, entry) in &self.entries {
            if !self.returning.contains_key(id)
                && let Some(returning) = entry.to_return(event, version)
            {
                self.returning.insert(id.clone(), returning);
            }
        }
        for returning in self.returning.values_mut() {
            returning.extra = quotas.extra_until(&returning.agent_id);
        }
    }

    fn drop_the_parked(&mut self) {
        for parked in std::mem::take(&mut self.parked) {
            self.entries.remove(&parked.id);
        }
    }

    pub(super) fn is_returning(&self, id: &str) -> bool {
        self.returning.contains_key(id)
    }

    pub(super) fn kept_messages(&self, id: &str) -> Option<Vec<String>> {
        let returning = self.returning.get(id).filter(|_| self.shutting_down)?;
        let ids = returning.messages().map(|queued| queued.queue_id.clone());
        Some(ids.collect())
    }
}

impl Sessions {
    pub(super) fn begin_shutdown(&self, reason: Option<StopReason>, limit: Instant) {
        let mut live = self.live();
        live.shutting_down = true;
        live.stopped_by = Some(limit);
        match reason {
            Some(reason) => live.keep_the_open_ones(reason, &self.version, &self.quotas),
            None => {
                live.drop_the_parked();
                live.returning.clear();
            }
        }
    }

    pub(super) async fn write_returns(&self) {
        self.remove_no_return(&self.data_dir);
        if let Err(e) = self.write_in_time().await {
            self.live().returning.clear();
            self.log.error(&format!(
                "The open sessions will not come back after this stop: {e}"
            ));
        }
    }

    async fn write_in_time(&self) -> Result<(), String> {
        let deadline = Instant::now() + WRITE_LIMIT;
        let state = Arc::new(Mutex::new(WriteState::Open));
        let of_the_write = state.clone();
        let (this, written_at) = (self.clone(), self.clock.now());
        let write = self.db.call(move |conn| {
            let rows = this.rows_to_write(written_at);
            table::write(conn, &rows, deadline.into_std(), &of_the_write)
        });
        match tokio::time::timeout_at(deadline, write).await {
            Ok(written) => written,
            Err(_) => {
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                if *state == WriteState::Committed {
                    return Ok(());
                }
                *state = WriteState::GivenUp;
                Err("the database was busy".to_string())
            }
        }
    }

    fn rows_to_write(&self, written_at: i64) -> Vec<Row> {
        let live = self.live();
        let returning = live.returning.iter();
        returning
            .map(|(id, returning)| Row::new(id, written_at, returning))
            .collect()
    }

    pub(super) fn leave_out_of_the_list(&self, id: &str, queue_id: &str) {
        {
            let mut live = self.live();
            if !live.shutting_down {
                return;
            }
            let Some(returning) = live.returning.get_mut(id) else {
                return;
            };
            let others = |queued: &Queued| queued.queue_id != queue_id;
            returning.unread.retain(others);
            returning.sent_since.retain(others);
        }
        let (this, id) = (self.clone(), id.to_string());
        let update = async move {
            if let Err(e) = this.update_the_list(&id).await {
                this.log.error(&format!(
                    "Session {id} may get a message again that it has read: {e}"
                ));
            }
        };
        self.list_updates().spawn(update);
    }

    async fn update_the_list(&self, id: &str) -> Result<(), String> {
        let (this, id) = (self.clone(), id.to_string());
        let update = move |conn: &mut Connection| {
            let newest = {
                let live = this.live();
                let returning = live.returning.get(&id);
                returning.map(table::unread_of).zip(live.stopped_by)
            };
            match newest {
                Some((unread, limit)) => {
                    table::rewrite_unread(conn, &id, &unread, limit.into_std())
                }
                None => Ok(()),
            }
        };
        self.db.call(update).await
    }

    fn list_updates(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.list_updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) async fn list_is_up_to_date(&self) {
        loop {
            let mut updates = std::mem::take(&mut *self.list_updates());
            if updates.is_empty() {
                return;
            }
            while updates.join_next().await.is_some() {}
        }
    }

    pub(crate) async fn expect_returns(&self, data_dir: &Path) {
        let no_return = data_dir.join(NO_RETURN_FILE);
        let wanted = !no_return.exists();
        let now = self.clock.now();
        let taken = self
            .db
            .call(move |conn| table::take(conn, now, wanted))
            .await;
        match taken {
            Ok(taken) => taken.into_iter().for_each(|taken| self.expect(taken)),
            Err(e) => {
                self.log
                    .error(&format!("Couldn't read which sessions to bring back: {e}"));
                return;
            }
        }
        self.remove_no_return(data_dir);
    }

    fn remove_no_return(&self, data_dir: &Path) {
        let no_return = data_dir.join(NO_RETURN_FILE);
        if let Err(e) = std::fs::remove_file(&no_return)
            && e.kind() != io::ErrorKind::NotFound
        {
            self.log
                .error(&format!("Couldn't remove {}: {e}", no_return.display()));
        }
    }

    fn expect(&self, taken: Taken) {
        let Taken { id, returning } = taken;
        let (agent_id, owner) = (returning.agent_id.clone(), returning.owner.clone());
        if let Some(until) = returning.extra {
            self.quotas.pause_until_read(self, &agent_id, until);
        }
        {
            let mut live = self.live();
            let last = returning.unread.last();
            live.counters.entry(id.clone()).or_default().prompts =
                last.map_or(0, |queued| number_of(&queued.queue_id));
            live.returning.insert(id.clone(), returning);
        }
        let gone = SessionError::SessionNotFound;
        if let Ok(Some(guard)) = self.register_start(&id, &agent_id, owner, true, gone) {
            guard.park();
        }
    }

    pub fn bring_back(&self) {
        let (ids, after_update) = {
            let live = self.live();
            let ids: Vec<String> = live.parked.iter().map(|parked| parked.id.clone()).collect();
            let mut returning = live.returning.values();
            (ids, returning.any(|one| one.event == StopReason::Update))
        };
        if ids.is_empty() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let mut stopping = this.stopping();
            tokio::select! {
                () = this.bring_all_back(ids, after_update) => {}
                _ = stopping.wait_for(|stopping| *stopping) => {}
            }
        });
    }

    async fn bring_all_back(&self, ids: Vec<String>, after_update: bool) {
        while after_update && self.is_installing().await {
            tokio::time::sleep(LOOK_AT_THE_INSTALL_EVERY).await;
        }
        let places = Arc::new(Semaphore::new(AT_ONCE));
        let mut returns = JoinSet::new();
        for id in ids {
            let place = places.clone().acquire_owned().await;
            let this = self.clone();
            returns.spawn(async move {
                this.bring_one_back(&id).await;
                drop(place);
            });
        }
        while returns.join_next().await.is_some() {}
    }

    async fn is_installing(&self) -> bool {
        let installing = self.installing.clone();
        super::off_db(move || installing()).await.unwrap_or(false)
    }

    async fn bring_one_back(&self, id: &str) {
        let agent_id = self
            .live()
            .returning
            .get(id)
            .map(|one| one.agent_id.clone());
        if let Some(agent_id) = agent_id {
            self.quotas.read_before_going_on(&agent_id).await;
        }
        let Some(guard) = self.unpark(id) else {
            return;
        };
        let over = self
            .live()
            .returning
            .get(id)
            .map(|one| one.over.subscribe());
        match self.start_return(id, &guard).await {
            Ok(again) => {
                self.run_again(guard, again);
                if let Some(mut over) = over {
                    let _ = over.changed().await;
                }
            }
            Err(e) => {
                self.log
                    .error(&format!("Session {id} did not come back: {e}"));
                let reason = Some(e.to_string());
                if self.end_return(id, guard, EndedBy::Agent, reason).await {
                    self.worker_did_not_come_back(id, false).await;
                }
            }
        }
    }

    async fn start_return(
        &self,
        id: &str,
        guard: &StartGuard<'_>,
    ) -> Result<StartedAgain, SessionError> {
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        let facts = self.facts_to_start(&row).await?;
        if self.is_unsaid(id) {
            return self.start_over(guard, row, facts).await;
        }
        let resume = Some(row.agent_session_id.clone());
        self.start_again(guard, row, facts, resume).await
    }

    pub(super) async fn cancel_return(&self, id: &str, by_lead: bool) -> bool {
        let agent_id = {
            let live = self.live();
            live.returning.get(id).map(|one| one.agent_id.clone())
        };
        let Some(guard) = self.unpark(id) else {
            return false;
        };
        let is_read = by_lead || self.is_leaving(id, &agent_id.unwrap_or_default());
        if self.end_return(id, guard, EndedBy::User, None).await {
            self.worker_did_not_come_back(id, is_read).await;
        }
        true
    }

    pub(super) async fn cancel_returns_of(&self, agent_id: &str) {
        let of_the_agent: Vec<String> = {
            let live = self.live();
            let ids = live.parked.iter().map(|parked| &parked.id);
            ids.filter(|id| {
                matches!(live.entries.get(*id), Some(Entry::Starting { agent_id: of, .. }) if of == agent_id)
            })
            .cloned()
            .collect()
        };
        for id in of_the_agent {
            self.cancel_return(&id, false).await;
        }
    }

    pub(super) fn drop_messages(&self, id: &str, returning: &Returning) -> Vec<Queued> {
        let dropped = returning.messages();
        dropped
            .inspect(|queued| {
                let data = json!({"queueId": queued.queue_id});
                self.publish("session.prompt_dropped", Some(id), data);
            })
            .filter(|queued| queued.command.is_none())
            .cloned()
            .collect()
    }

    pub(super) fn queue_for_return(
        &self,
        id: &str,
        text: &str,
        pictures: &[String],
    ) -> Result<Option<String>, SessionError> {
        let mut live = self.live();
        if !live.is_returning(id) {
            return Ok(None);
        }
        if live.shutting_down {
            return Err(SessionError::ShuttingDown);
        }
        if let Some(Entry::Running(handle)) = live.entries.get(id)
            && handle.ending
        {
            return Err(SessionError::SessionEnded);
        }
        let counters = live.counters.entry(id.to_string()).or_default();
        counters.prompts += 1;
        let queue_id = format!("p{}", counters.prompts);
        let queued = Queued {
            queue_id: queue_id.clone(),
            text: text.to_string(),
            pictures: pictures.to_vec(),
            mail: None,
            command: None,
            deferred: false,
            notes: Vec::new(),
            note_ids: Vec::new(),
            of_team: None,
            run: None,
            is_silent: false,
            by_user: true,
        };
        self.publish("session.prompt_queued", Some(id), shown(&queued));
        if let Some(returning) = live.returning.get_mut(id) {
            returning.sent_since.push(queued);
        }
        Ok(Some(queue_id))
    }

    pub(super) fn is_unsaid(&self, id: &str) -> bool {
        let live = self.live();
        live.returning.get(id).is_some_and(|one| one.unsaid)
    }

    pub(super) fn queued_for_return(&self, id: &str) -> Option<(u64, Vec<Queued>)> {
        let live = self.live();
        let returning = live.returning.get(id)?;
        Some((self.seq(), returning.messages().cloned().collect()))
    }

    async fn end_return(
        &self,
        id: &str,
        guard: StartGuard<'_>,
        by: EndedBy,
        exit_reason: Option<String>,
    ) -> bool {
        let view = self.ended_view(id, exit_reason.clone()).await;
        let runs = self.runs_of_return(id).await;
        {
            let mut live = self.live();
            if live.shutting_down {
                drop(live);
                return false;
            }
            guard.give_up(&mut live);
            let returning = live.returning.remove(id);
            let dropped = returning.map(|returning| self.drop_messages(id, &returning));
            live.ended.insert(
                id.to_string(),
                EndedInfo {
                    by,
                    exit_reason,
                    not_sent: dropped.unwrap_or_default(),
                },
            );
            if let Some(view) = view {
                let data = serde_json::to_value(view).unwrap_or_default();
                self.publish("session.updated", Some(id), data);
            }
        }
        self.end_runs(runs, RunEnd::of_return(by)).await;
        self.forget_return(id).await;
        true
    }

    pub(super) async fn note_held(&self, id: &str) {
        let now = self.clock.now();
        let row = {
            let live = self.live();
            let entry = live.entries.get(id);
            let held = entry.and_then(|entry| entry.to_return(StopReason::Update, &self.version));
            held.map(|mut held| {
                held.extra = self.quotas.extra_until(&held.agent_id);
                Row::new(id, now, &held)
            })
        };
        let Some(row) = row else {
            return;
        };
        if let Err(e) = self.db.call(move |conn| table::hold(conn, &row)).await {
            self.log.error(&format!(
                "Couldn't note that session {id} waits for its quota: {e}"
            ));
        }
    }

    pub(super) async fn forget_return(&self, id: &str) {
        let key = id.to_string();
        let forgotten = self.db.call(move |conn| table::forget(conn, &key)).await;
        if let Err(e) = forgotten {
            self.log
                .error(&format!("Couldn't forget the return of session {id}: {e}"));
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
