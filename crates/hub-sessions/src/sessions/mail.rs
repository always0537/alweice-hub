use hub_agent_base::session::Mail;

use super::live::WhilePaused;
use super::{Caller, Launch, SessionError, Sessions, db};

pub type Delivered = (Result<(), SessionError>, Option<Launch>);

impl Sessions {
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

#[cfg(test)]
mod tests;
