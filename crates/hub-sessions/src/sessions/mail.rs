use hub_agent_base::session::Mail;
use hub_base::caller::OWN;

use super::live::WhilePaused;
use super::{Caller, Launch, SessionError, Sessions, db};

pub type Delivered = (Result<(), SessionError>, Option<Launch>);

#[derive(Debug, Clone)]
pub struct Reachable {
    pub id: String,
    pub title: String,
    pub agent_name: String,
    pub cwd: String,
    pub updated_at: i64,
    pub running: bool,
}

impl Sessions {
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

    pub async fn deliver(&self, id: &str, mail: Mail) -> Result<(), SessionError> {
        self.deliver_as(id, mail, Caller::Here).await.0
    }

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
        self.ready_for(id, caller, launch).await?;
        self.prompt_mail(id, mail).await
    }

    pub(super) async fn ready_for(
        &self,
        id: &str,
        caller: Caller,
        launch: &mut Option<Launch>,
    ) -> Result<(), SessionError> {
        let (_, new) = self.resume_now(id, &caller, WhilePaused::Refuse).await?;
        launch.clone_from(&new);
        let caller = match new {
            Some(new) => Caller::Elsewhere {
                launch: Some(new),
                tools: None,
            },
            None => caller,
        };
        self.may_talk(id, &caller).await
    }
}
