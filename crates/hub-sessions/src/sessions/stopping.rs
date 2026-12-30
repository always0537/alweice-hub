use hub_agent_base::session::BackgroundKind;
use hub_base::still_working::StillWorking;

use super::live::{Entry, Handle, Live};
use super::{SessionState, Sessions, db};

#[derive(Clone)]
pub(super) struct Names {
    pub title: String,
    pub agent: String,
}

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
        let work = Work {
            needs_you: self.state == SessionState::Waiting,
            turn: self.turn_running || self.compacting || self.has_unread,
            background: self
                .background
                .iter()
                .filter(|item| item.kind != BackgroundKind::Scheduled)
                .count(),
        };
        (work.needs_you || work.turn || work.background > 0).then_some(work)
    }
}

impl Live {
    fn still_working(&self) -> Vec<StillWorking> {
        let mut working: Vec<StillWorking> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| match entry {
                Entry::Running(handle) => Some(handle.work()?.of_session(id, &handle.names)),
                Entry::Starting { .. } => None,
            })
            .collect();
        working.sort_by(|a, b| a.id.cmp(&b.id));
        working
    }
}

impl Sessions {
    pub async fn still_working(&self) -> Vec<StillWorking> {
        self.read_names().await;
        self.live().still_working()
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
