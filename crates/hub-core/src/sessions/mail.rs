//! Handing a session's agent a mail from another session (PRD-57 I5).

use hub_agent::session::Mail;

use super::live::WhilePaused;
use super::{Caller, Launch, SessionError, Sessions, db};

/// What became of a mail, and the launch the caller got when an ended session was started for it,
/// also when the mail then did not reach the agent.
pub(crate) type Delivered = (Result<(), SessionError>, Option<Launch>);

impl Sessions {
    /// Hands `mail` to the agent of session `id`, starting it first when it has ended: the
    /// session is this Hub's own then. `Ok` means the agent was given it, not that it read it.
    /// The mail is kept nowhere: after an error it is gone.
    pub async fn deliver(&self, id: &str, mail: Mail) -> Result<(), SessionError> {
        self.deliver_as(id, mail, Caller::Here).await.0
    }

    /// [`Sessions::deliver`] for `caller`, whose the session must be when it runs, and is once it
    /// was started. Run in its own task, so a caller that goes away does not leave a session
    /// started for nothing.
    pub(crate) async fn deliver_as(&self, id: &str, mail: Mail, caller: Caller) -> Delivered {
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
            Some(new) => Caller::Elsewhere(Some(new)),
            None => caller,
        };
        // It may have been taken over since.
        self.may_talk(id, &caller).await?;
        self.prompt_mail(id, mail).await
    }
}
