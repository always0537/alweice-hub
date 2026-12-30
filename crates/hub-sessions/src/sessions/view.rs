//! Putting a session's row together with what is checked now (its agent's status, its working
//! folder) and what only this run of the core knows (whether it runs, why it ended).

use std::collections::HashMap;
use std::path::Path;

use hub_agent_base::registry::{self, Record};
use hub_agent_base::session::BackgroundItem;
use hub_agent_base::{AgentEnv, Kinds, Status};

use hub_folders::{FolderView, Folders};

use super::db::Row;
use super::{Attention, Resumable, SessionError, SessionState, SessionView, Sessions, off_db};

/// What a view needs that is checked now.
#[derive(Debug, Clone)]
pub(super) struct Facts {
    /// What people call the agent's kind.
    pub kind_name: String,
    pub status: Status,
    pub hint: Option<String>,
    pub cwd_ok: bool,
    /// What git says about the working folder.
    pub folder: FolderView,
}

impl Facts {
    /// Whether the session could be resumed: the agent's status first, then its folder.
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

/// The facts of each row, in order. Each agent's status is checked once (K107). Without a home
/// every agent is `cli_not_found` with the no-home message (DESIGN-05 K116). Touches the file
/// system: run it off the async threads.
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
    /// The views of `rows`, in the same order.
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
            .map(|(row, facts)| {
                let (state, turn_running, background, exit_reason, owner) = self.state_of(&row.id);
                SessionView {
                    asks: self.asks_of(&row.id),
                    ..row.view(state, turn_running, background, exit_reason, owner, facts)
                }
            })
            .collect())
    }

    /// The facts of one row, checked now.
    pub(super) async fn facts_of(&self, row: &Row) -> Result<Facts, SessionError> {
        let (env, folders) = (self.env.clone(), self.folders.clone());
        let kinds = self.kinds.clone();
        let rows = vec![row.clone()];
        let mut facts = off_db(move || facts(&rows, env.as_ref(), &folders, &kinds)).await?;
        Ok(facts.remove(0))
    }

    pub(super) async fn view(&self, row: Row) -> Result<SessionView, SessionError> {
        let mut views = self.views(vec![row]).await?;
        Ok(views.remove(0))
    }
}

impl Row {
    pub fn view(
        &self,
        state: SessionState,
        turn_running: bool,
        background: Vec<BackgroundItem>,
        exit_reason: Option<String>,
        owner: Option<String>,
        facts: &Facts,
    ) -> SessionView {
        SessionView {
            id: self.id.clone(),
            agent_id: self.agent_id.clone(),
            agent_name: self.agent_name.clone(),
            kind_name: facts.kind_name.clone(),
            agent_session_id: self.agent_session_id.clone(),
            cwd: self.cwd.clone(),
            title: self.title.clone(),
            updated_at: self.updated_at,
            state,
            turn_running,
            background,
            exit_reason,
            resumable: facts.resumable(&self.cwd),
            agent_status: facts.status,
            agent_hint: facts.hint.clone(),
            attention: self.attention.as_deref().and_then(Attention::from_db),
            pinned_at: self.pinned_at,
            last_sent_at: self.last_sent_at,
            owner,
            folder: facts.folder.clone(),
            lead: self.lead.clone(),
            team: self.team.clone(),
            report: self.report,
            unread: self.unread.clone(),
            asks: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
