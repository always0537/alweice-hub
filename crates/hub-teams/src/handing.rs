use std::future::Future;
use std::sync::Arc;

use hub_agent_base::session::Mail;
use tokio::sync::watch;

use crate::act::{ActError, MailStatus, TeamMail};
use crate::acting::Place;
use crate::changes::TeamChanges;

pub(crate) fn is_not_ours_yet(why: &ActError) -> bool {
    matches!(why, ActError::Refused { code, .. } if code == "STARTED_ELSEWHERE")
}

#[derive(Clone)]
pub(crate) struct Handing {
    pub changes: Arc<TeamChanges>,
    closing: watch::Receiver<bool>,
}

impl Handing {
    pub(crate) fn new(changes: Arc<TeamChanges>, closing: watch::Receiver<bool>) -> Handing {
        Handing { changes, closing }
    }

    pub(crate) fn runs_team_of(&self, lead: &Place) -> bool {
        let lead = self.changes.live.get(lead);
        lead.is_none_or(|lead| self.changes.why_not_its_team(&lead).is_none())
    }

    pub(crate) fn until_closing(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut closing = self.closing.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = work => {}
                _ = closing.wait_for(|closing| *closing) => {}
            }
        });
    }

    pub(crate) async fn hand(
        &self,
        lead: &Place,
        id: String,
        mail: Mail,
        wake: bool,
    ) -> Result<MailStatus, ActError> {
        let mail = TeamMail {
            id,
            mail,
            wake,
            start: false,
        };
        self.changes.acting.mail(lead, mail).await
    }

    pub(crate) fn log_refused(&self, doing: &str, worker: &Place, code: &str, message: &str) {
        self.changes.log.error(&format!(
            "Couldn't {doing} of worker {}: {code}: {message}",
            worker.session
        ));
    }
}
