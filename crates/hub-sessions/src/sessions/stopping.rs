use std::time::Duration;

use hub_agent_base::session::{BackgroundKind, HubEvent, HubNews, Item, Mail};
use hub_live::still_working::StillWorking;
use serde_json::json;
use tokio::sync::{oneshot, watch};

use super::actor::{Command, Message};
use super::live::{Entry, Handle, Live};
use super::{SessionState, Sessions, WaitsFor, db};

pub(crate) const STOPPED_AFTER: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(super) struct Names {
    pub title: String,
    pub agent: String,
}

#[derive(Clone, Default)]
pub(super) struct Stopping {
    asked: bool,
    by_user: bool,
    goes_on: bool,
    waited_for: Option<Work>,
}

impl Stopping {
    pub(super) fn is_asked(&self) -> bool {
        self.asked
    }

    pub(super) fn is_followed_by_more(&self) -> bool {
        self.goes_on || (self.asked && !self.by_user)
    }
}

#[derive(Clone)]
pub(super) struct Work {
    needs_you: bool,
    turn: bool,
    background: usize,
}

impl Work {
    fn of_session(&self, id: &str, names: &Names) -> StillWorking {
        StillWorking {
            id: id.to_string(),
            title: names.title.clone(),
            agent: names.agent.clone(),
            needs_you: self.needs_you,
            turn: self.turn,
            background: self.background,
        }
    }
}

impl Handle {
    pub(super) fn work(&self) -> Option<Work> {
        let waits = self.state == SessionState::Waiting;
        let waits_for_lead_only = waits && self.waits_for_lead_only();
        let work = Work {
            needs_you: waits && !waits_for_lead_only,
            turn: self.turn_running || self.compacting || self.has_unread || waits_for_lead_only,
            background: self
                .background
                .iter()
                .filter(|item| item.kind != BackgroundKind::Scheduled)
                .count(),
        };
        (work.needs_you || work.turn || work.background > 0).then_some(work)
    }

    fn waits_for_lead_only(&self) -> bool {
        let mut open = self.asks.iter().filter(|ask| ask.outcome.is_none());
        !self.asks.is_empty() && !open.any(|ask| ask.to == WaitsFor::User)
    }

    pub(super) fn has_to_go_on(&self) -> bool {
        (self.stopping.asked || self.work().is_some()) && !self.stopping.by_user
    }

    pub(super) fn begin_to_end(&mut self) {
        self.ending = true;
        self.stopping.waited_for = None;
    }
}

impl Live {
    fn running(&mut self, id: &str) -> Option<&mut Handle> {
        match self.entries.get_mut(id) {
            Some(Entry::Running(handle)) => Some(handle),
            _ => None,
        }
    }

    pub(super) fn publish_waiting(&self) {
        let mut waiting: Vec<StillWorking> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| match entry {
                Entry::Running(handle) => {
                    let work = handle.stopping.waited_for.as_ref()?;
                    Some(work.of_session(id, &handle.names))
                }
                Entry::Starting { .. } => None,
            })
            .collect();
        waiting.sort_by(|a, b| a.id.cmp(&b.id));
        self.waiting.send_if_modified(|last| {
            let changed = *last != waiting;
            *last = waiting;
            changed
        });
    }

    pub(super) fn waited_for_without_work(&mut self, id: &str) -> bool {
        let Some(handle) = self.running(id) else {
            return false;
        };
        if handle.stopping.waited_for.is_none() {
            return false;
        }
        let Some(work) = handle.work() else {
            return true;
        };
        handle.stopping.waited_for = Some(work);
        self.publish_waiting();
        false
    }

    pub(super) fn wait_no_longer_for(&mut self, id: &str) {
        if let Some(handle) = self.running(id) {
            handle.stopping.waited_for = None;
        }
        self.publish_waiting();
    }

    pub(super) fn stopping_of(&self, id: &str) -> Stopping {
        match self.entries.get(id) {
            Some(Entry::Running(handle)) => handle.stopping.clone(),
            _ => Stopping::default(),
        }
    }
}

impl Sessions {
    fn change_stopping(&self, live: &mut Live, id: &str, change: impl FnOnce(&mut Stopping)) {
        let Some(handle) = live.running(id) else {
            return;
        };
        let before = handle.stopping.is_followed_by_more();
        change(&mut handle.stopping);
        self.tell_if_it_goes_on(id, before, &handle.stopping);
    }

    fn tell_if_it_goes_on(&self, id: &str, before: bool, now: &Stopping) {
        let goes_on_later = now.is_followed_by_more();
        if goes_on_later != before {
            let patch = json!({ "goesOnLater": goes_on_later });
            self.publish("session.patch", Some(id), patch);
        }
    }

    pub(super) fn user_stopped(&self, id: &str) {
        let mut live = self.live();
        self.change_stopping(&mut live, id, |stopping| stopping.by_user = stopping.asked);
        live.wait_no_longer_for(id);
    }

    pub(super) fn is_told_to_go_on(&self, id: &str) {
        self.change_stopping(&mut self.live(), id, |stopping| stopping.goes_on = false);
    }

    pub(super) fn user_or_session_wrote(&self, id: &str) {
        self.change_stopping(&mut self.live(), id, |stopping| stopping.by_user = false);
    }

    pub async fn ask_to_stop(&self) {
        self.read_names().await;
        let mut live = self.live();
        if live.asked_to_stop {
            return;
        }
        live.asked_to_stop = true;
        for (id, entry) in &mut live.entries {
            if let Entry::Running(handle) = entry
                && !handle.ending
                && let Some(work) = handle.work()
            {
                let before = handle.stopping.is_followed_by_more();
                handle.stopping = Stopping {
                    asked: true,
                    by_user: false,
                    goes_on: false,
                    waited_for: Some(work),
                };
                self.tell_if_it_goes_on(id, before, &handle.stopping);
                self.tell(id, handle, HubEvent::Stop);
            }
        }
        live.publish_waiting();
    }

    pub fn waiting(&self) -> watch::Receiver<Vec<StillWorking>> {
        self.live().waiting.subscribe()
    }

    pub async fn go_on(&self) {
        let mut live = self.live();
        live.asked_to_stop = false;
        for (id, entry) in &mut live.entries {
            if let Entry::Running(handle) = entry {
                let stopping = std::mem::take(&mut handle.stopping);
                if stopping.asked && !stopping.by_user && !handle.ending {
                    handle.has_to_be_told();
                    handle.stopping.goes_on = true;
                    let _ = handle.commands.send(Command::GoOn);
                    if let Err(e) = self.refuse_paused(&handle.agent_id) {
                        let event = HubEvent::NotUpdated;
                        let not_told = format!("Session {id} was not told {event:?}: {e}");
                        self.log.info(&not_told);
                    }
                }
            }
        }
        live.publish_waiting();
    }

    fn tell(&self, id: &str, handle: &Handle, event: HubEvent) {
        if let Err(e) = self.refuse_paused(&handle.agent_id) {
            self.log
                .info(&format!("Session {id} was not told {event:?}: {e}"));
            return;
        }
        let failed = format!("Session {id} was not told {event:?}");
        let news = HubNews {
            event,
            schedules: false,
            unanswered: false,
            idle: false,
        };
        let mail = Mail::from_hub(self.computer_name.as_str(), news);
        let (reply, answer) = oneshot::channel();
        let message = Message::mail(mail);
        let _ = handle.commands.send(Command::Prompt { message, reply });
        let log = self.log.clone();
        tokio::spawn(async move {
            if let Ok(Err(e)) = answer.await {
                log.error(&format!("{failed}: {e}"));
            }
        });
    }

    pub(super) async fn result_to_see(&self, id: &str, by_user: bool) {
        if !self.is_waited_for(id) {
            self.attention_done(id, by_user).await;
        }
    }

    fn is_waited_for(&self, id: &str) -> bool {
        self.live()
            .running(id)
            .is_some_and(|handle| handle.stopping.waited_for.is_some())
    }

    pub(super) fn name_this_machine(&self, items: &mut [Item]) {
        for item in items {
            if let Item::User {
                mail: Some(mail), ..
            } = item
                && mail.hub.is_some()
            {
                mail.from.machine.clone_from(&self.computer_name);
            }
        }
    }

    async fn read_names(&self) {
        let rows = match self.with_db(|conn| db::list(conn)).await {
            Ok(rows) => rows,
            Err(e) => {
                self.log
                    .error(&format!("Couldn't read the names of the sessions: {e}"));
                return;
            }
        };
        let mut live = self.live();
        for row in rows {
            if let Some(Entry::Running(handle)) = live.entries.get_mut(&row.id) {
                handle.names = Names {
                    title: row.title,
                    agent: row.agent_name,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
