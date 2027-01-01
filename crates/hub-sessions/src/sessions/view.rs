use std::collections::HashMap;
use std::path::Path;

use hub_agent_base::registry::{self, Record};
use hub_agent_base::session::BackgroundItem;
use hub_agent_base::{AgentEnv, Kinds, Status};
use hub_live::caller::Owner;

use hub_folders::{FolderView, Folders};

use super::db::{self, Row};
use super::returns::ReturnNote;
use super::{Attention, Resumable, SessionError, SessionState, SessionView, Sessions, off_db};

pub(super) struct Now {
    pub state: SessionState,
    pub turn_running: bool,
    pub background: Vec<BackgroundItem>,
    pub exit_reason: Option<String>,
    pub owner: Option<String>,
    pub returning: bool,
    pub goes_on_later: bool,
    pub return_notes: Vec<ReturnNote>,
}

impl Now {
    pub fn started_by(owner: &Owner) -> Now {
        Now {
            state: SessionState::Running,
            turn_running: false,
            background: Vec::new(),
            exit_reason: None,
            owner: Some(owner.label()),
            returning: false,
            goes_on_later: false,
            return_notes: Vec::new(),
        }
    }

    pub fn ended(exit_reason: Option<String>) -> Now {
        Now {
            state: SessionState::Ended,
            turn_running: false,
            background: Vec::new(),
            exit_reason,
            owner: None,
            returning: false,
            goes_on_later: false,
            return_notes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Facts {
    pub kind_name: String,
    pub status: Status,
    pub hint: Option<String>,
    pub cwd_ok: bool,
    pub folder: FolderView,
}

impl Facts {
    pub fn resumable(&self, cwd: &str) -> Resumable {
        if self.status != Status::Ok {
            return Resumable {
                ok: false,
                reason: self.hint.clone(),
            };
        }
        if !self.cwd_ok {
            return Resumable {
                ok: false,
                reason: Some(SessionError::ResumeCwdNotFound(cwd.to_string()).to_string()),
            };
        }
        Resumable {
            ok: true,
            reason: None,
        }
    }
}

pub(super) fn facts(
    rows: &[Row],
    env: Option<&AgentEnv>,
    folders: &Folders,
    kinds: &Kinds,
) -> Vec<Facts> {
    let mut shown: HashMap<String, (Status, Option<String>)> = HashMap::new();
    match env {
        None => {
            let no_home = Some(hub_platform::NO_HOME_MESSAGE.to_string());
            for row in rows {
                shown.insert(row.agent_id.clone(), (Status::CliNotFound, no_home.clone()));
            }
        }
        Some(env) => {
            let mut records = Vec::new();
            for row in rows {
                if !records.iter().any(|r: &Record| r.id == row.agent_id) {
                    records.push(Record {
                        id: row.agent_id.clone(),
                        kind: row.kind.clone(),
                        dir: row.dir.clone(),
                        name: row.agent_name.clone(),
                    });
                }
            }
            for agent in registry::show(records, env, kinds) {
                shown.insert(agent.id, (agent.status, agent.hint));
            }
        }
    }
    rows.iter()
        .map(|row| {
            let (status, hint) = shown[&row.agent_id].clone();
            Facts {
                kind_name: kinds
                    .find(&row.kind)
                    .map_or_else(|| row.kind.clone(), |k| k.kind_name().to_string()),
                status,
                hint,
                cwd_ok: Path::new(&row.cwd).is_dir(),
                folder: folders.get(Path::new(&row.cwd)),
            }
        })
        .collect()
}

impl Sessions {
    pub(super) async fn views(&self, rows: Vec<Row>) -> Result<Vec<SessionView>, SessionError> {
        let (env, folders) = (self.env.clone(), self.folders.clone());
        let kinds = self.kinds.clone();
        let (rows, facts) = off_db(move || {
            let facts = facts(&rows, env.as_ref(), &folders, &kinds);
            (rows, facts)
        })
        .await?;
        Ok(rows
            .iter()
            .zip(&facts)
            .map(|(row, facts)| SessionView {
                asks: self.asks_of(&row.id),
                ..row.view(self.state_of(&row.id), facts)
            })
            .collect())
    }

    pub(super) async fn facts_of(&self, row: &Row) -> Result<Facts, SessionError> {
        let (env, folders) = (self.env.clone(), self.folders.clone());
        let kinds = self.kinds.clone();
        let rows = vec![row.clone()];
        let mut facts = off_db(move || facts(&rows, env.as_ref(), &folders, &kinds)).await?;
        Ok(facts.remove(0))
    }

    pub(super) async fn ended_view(
        &self,
        id: &str,
        exit_reason: Option<String>,
    ) -> Option<SessionView> {
        let key = id.to_string();
        let row = match self.with_db(move |conn| db::find(conn, &key)).await {
            Ok(row) => row?,
            Err(e) => {
                self.log
                    .error(&format!("Couldn't read ended session {id}: {e}"));
                return None;
            }
        };
        match self.facts_of(&row).await {
            Ok(facts) => Some(row.view(Now::ended(exit_reason), &facts)),
            Err(e) => {
                self.log
                    .error(&format!("Couldn't describe ended session {id}: {e}"));
                None
            }
        }
    }

    pub(super) async fn view(&self, row: Row) -> Result<SessionView, SessionError> {
        let mut views = self.views(vec![row]).await?;
        Ok(views.remove(0))
    }
}

impl Row {
    pub fn view(&self, now: Now, facts: &Facts) -> SessionView {
        SessionView {
            id: self.id.clone(),
            agent_id: self.agent_id.clone(),
            agent_name: self.agent_name.clone(),
            kind_name: facts.kind_name.clone(),
            agent_session_id: self.agent_session_id.clone(),
            cwd: self.cwd.clone(),
            title: self.title.clone(),
            updated_at: self.updated_at,
            state: now.state,
            turn_running: now.turn_running,
            background: now.background,
            exit_reason: now.exit_reason,
            resumable: facts.resumable(&self.cwd),
            agent_status: facts.status,
            agent_hint: facts.hint.clone(),
            attention: self.attention.as_deref().and_then(Attention::from_db),
            pinned_at: self.pinned_at,
            last_sent_at: self.last_sent_at,
            owner: now.owner,
            returning: now.returning,
            goes_on_later: now.goes_on_later,
            return_notes: now.return_notes,
            folder: facts.folder.clone(),
            lead: self.lead.clone(),
            team: self.team.clone(),
            report: self.report,
            unread: self.unread.clone(),
            asks: Vec::new(),
            schedule: self.schedule.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
