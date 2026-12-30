//! Handing a session's agent a mail from another session (PRD-57 I5).

use hub_agent_base::session::Mail;
use hub_base::caller::OWN;

use super::live::WhilePaused;
use super::{Caller, Launch, SessionError, Sessions, db};

/// What became of a mail, and the launch the caller got when an ended session was started for it,
/// also when the mail then did not reach the agent.
pub type Delivered = (Result<(), SessionError>, Option<Launch>);

/// A session of this machine that a session of this Hub's own can send a mail to.
#[derive(Debug, Clone)]
pub struct Reachable {
    pub id: String,
    pub title: String,
    pub agent_name: String,
    pub cwd: String,
    /// Unix seconds.
    pub updated_at: i64,
    pub running: bool,
}

impl Sessions {
    /// This Hub's own running sessions and every ended one, newest change first (the same time:
    /// newest id first).
    pub async fn reachable(&self) -> Result<Vec<Reachable>, SessionError> {
        let rows = self.with_db(|conn| db::list(conn)).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let owner = self.owner_label(&row.id);
                if owner.as_deref().is_some_and(|owner| owner != OWN) {
                    return None;
                }
                Some(Reachable {
                    running: owner.is_some(),
                    id: row.id,
                    title: row.title,
                    agent_name: row.agent_name,
                    cwd: row.cwd,
                    updated_at: row.updated_at,
                })
            })
            .collect())
    }

    /// Hands `mail` to the agent of session `id`, starting it first when it has ended: the
    /// session is this Hub's own then. `Ok` means the agent was given it, not that it read it.
    /// The mail is kept nowhere: after an error it is gone.
    pub async fn deliver(&self, id: &str, mail: Mail) -> Result<(), SessionError> {
        self.deliver_as(id, mail, Caller::Here).await.0
    }

    /// [`Sessions::deliver`] for `caller`, whose the session must be when it runs, and is once it
    /// was started. Run in its own task, so a caller that goes away does not leave a session
    /// started for nothing.
    pub async fn deliver_as(&self, id: &str, mail: Mail, caller: Caller) -> Delivered {
        let (this, id) = (self.clone(), id.to_string());
        let task = tokio::spawn(async move {
            let mut launch = None;
            let result = this.deliver_now(&id, mail, caller, &mut launch).await;
            (result, launch)
        });
        task.await.unwrap_or_else(|e| (Err(db::internal(e)), None))
    }

    async fn deliver_now(
        &self,
        id: &str,
        mail: Mail,
        caller: Caller,
        launch: &mut Option<Launch>,
    ) -> Result<(), SessionError> {
        if mail.text.trim().is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        let (_, new) = self.resume_now(id, &caller, WhilePaused::Refuse).await?;
        launch.clone_from(&new);
        let caller = match new {
            Some(new) => Caller::Elsewhere {
                launch: Some(new),
                // Its agent has started already.
                tools: None,
            },
            None => caller,
        };
        // It may have been taken over since.
        self.may_talk(id, &caller).await?;
        self.prompt_mail(id, mail).await
    }
}
