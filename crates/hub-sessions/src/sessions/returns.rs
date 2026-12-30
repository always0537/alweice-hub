use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hub_agent_base::session::BackgroundKind;
use hub_base::stop::StopReason;
use hub_live::caller::Owner;
use tokio::time::Instant;

use super::live::{Entry, Handle, Live};
use super::{Queued, SessionState, Sessions};

mod table;

use table::{Row, WriteState};

const WRITE_LIMIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Settings {
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Unfinished {
    pub go_on: bool,
    pub schedules: bool,
    pub unanswered: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Returning {
    pub owner: Owner,
    pub from_version: String,
    pub unfinished: Unfinished,
    pub settings: Settings,
    pub queue: Vec<Queued>,
}

impl Handle {
    fn unfinished(&self) -> Unfinished {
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
    fn to_return(&self, from_version: &str) -> Option<Returning> {
        let nothing_done_yet = |owner: &Owner| Returning {
            owner: owner.clone(),
            from_version: from_version.to_string(),
            unfinished: Unfinished::default(),
            settings: Settings::default(),
            queue: Vec::new(),
        };
        match self {
            Entry::Running(handle) if !handle.ending => Some(Returning {
                unfinished: handle.unfinished(),
                settings: handle.settings.clone(),
                queue: handle.unread.clone(),
                ..nothing_done_yet(&handle.owner)
            }),
            Entry::Starting {
                owner,
                in_list: true,
                ..
            } => Some(nothing_done_yet(owner)),
            Entry::Running(_) | Entry::Starting { .. } => None,
        }
    }
}

impl Live {
    fn keep_the_open_ones(&mut self, version: &str) {
        for (id, entry) in &self.entries {
            if !self.returning.contains_key(id)
                && let Some(returning) = entry.to_return(version)
            {
                self.returning.insert(id.clone(), returning);
            }
        }
    }

    pub(super) fn kept_messages(&self, id: &str) -> Option<Vec<String>> {
        let returning = self.returning.get(id).filter(|_| self.shutting_down)?;
        let ids = returning.queue.iter().map(|queued| queued.queue_id.clone());
        Some(ids.collect())
    }
}

impl Sessions {
    pub(super) fn begin_shutdown(&self, reason: Option<StopReason>) {
        let mut live = self.live();
        live.shutting_down = true;
        match reason {
            Some(_) => live.keep_the_open_ones(&self.version),
            None => live.returning.clear(),
        }
    }

    pub(super) async fn write_returns(&self, reason: StopReason) {
        let returning = self.live().returning.clone();
        if let Err(e) = self.write_in_time(reason, returning).await {
            self.live().returning.clear();
            self.log.error(&format!(
                "The open sessions will not come back after this stop: {e}"
            ));
        }
    }

    async fn write_in_time(
        &self,
        reason: StopReason,
        returning: HashMap<String, Returning>,
    ) -> Result<(), String> {
        let deadline = Instant::now() + WRITE_LIMIT;
        let written_at = self.clock.now();
        let rows: Vec<Row> = returning
            .into_iter()
            .map(|(id, returning)| Row::new(id, reason, written_at, &returning))
            .collect();
        let state = Arc::new(Mutex::new(WriteState::Open));
        let of_the_write = state.clone();
        let write = self
            .db
            .call(move |conn| table::write(conn, &rows, deadline.into_std(), &of_the_write));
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
}
