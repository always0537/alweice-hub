use hub_agent_base::session::{BackgroundKind, HubCommand, SessionEvent, Trigger};

use super::super::driver_reason;
use super::Actor;

pub(super) const COMPACT: HubCommand = HubCommand::Compact { instruction: None };

impl Actor {
    pub(super) fn in_a_compaction_of_the_hub(
        &mut self,
        event: SessionEvent,
    ) -> Option<SessionEvent> {
        if !self.hub_compacts {
            return Some(event);
        }
        match event {
            SessionEvent::Text { .. } | SessionEvent::Thinking { .. } => None,
            SessionEvent::CompactStarted {
                trigger: Trigger::Manual,
            } => Some(SessionEvent::CompactStarted {
                trigger: Trigger::Hub,
            }),
            SessionEvent::PromptTaken { .. } => {
                self.hub_compacts = false;
                Some(event)
            }
            _ => Some(event),
        }
    }

    pub(super) async fn compact_once_settled(&mut self) {
        if self.live.tells_settled() {
            self.checks_when_settled = true;
        } else {
            self.compact_if_full().await;
        }
    }

    pub(super) async fn compact_if_full(&mut self) {
        let Some(usage) = self.usage.filter(|_| self.may_compact_by_itself()) else {
            return;
        };
        match self.sessions.auto_compact_of(&self.id).await {
            Ok(threshold) if usage.reaches(threshold) => self.compact_by_itself().await,
            Ok(_) => {}
            Err(e) => self.sessions.log.error(&format!(
                "Couldn't read when to compact session {}: {e}",
                self.id
            )),
        }
    }

    fn may_compact_by_itself(&self) -> bool {
        let is_hub_stopping = {
            let live = self.sessions.live();
            live.asked_to_stop || live.shutting_down
        };
        let is_paused =
            self.waits_for_quota || self.sessions.refuse_paused(&self.agent_id).is_err();
        let mut background = self.background.iter();
        !self.ending
            && !self.stopping
            && !is_hub_stopping
            && !is_paused
            && self.open.is_empty()
            && background.all(|item| item.kind == BackgroundKind::Scheduled)
            && self.unread.is_empty()
            && self.queue.is_empty()
    }

    async fn compact_by_itself(&mut self) {
        if !self.may_be_given() {
            return;
        }
        match self.live.run_command(&COMPACT).await {
            Ok(()) => {
                self.hub_compacts = true;
                self.in_flight.insert(COMPACT.name());
                self.set_turn_running(true);
            }
            Err(e) => self.sessions.log.error(&format!(
                "Couldn't compact session {}: {}",
                self.id,
                driver_reason(&e)
            )),
        }
    }
}

#[cfg(test)]
mod tests;
