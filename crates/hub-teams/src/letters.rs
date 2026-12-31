use std::time::Duration;

use hub_agent_base::session::{self, MailKind};
use hub_machines::messages::{Handed, Mail};
use ulid::Ulid;

use crate::act::{ActError, TeamMail};
use crate::acting::Place;
use crate::open::{RESEND_AFTER, TOOL_WAIT};
use crate::session::Session;
use crate::state::Inner;

#[cfg(test)]
mod tests;

pub(crate) const SEND_WAIT: Duration = TOOL_WAIT.saturating_sub(Duration::from_secs(10));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InTeam {
    Lead,
    Worker,
    Teammate,
}

pub(crate) fn in_team(by: &Session, other: &Session) -> Option<InTeam> {
    match (by.led_by(), other.led_by()) {
        _ if by.id == other.id => None,
        (Some(lead), _) if lead == other.id => Some(InTeam::Lead),
        (_, Some(lead)) if lead == by.id => Some(InTeam::Worker),
        (Some(lead), Some(same)) if lead == same => Some(InTeam::Teammate),
        _ => None,
    }
}

impl Inner {
    pub(crate) async fn send(&self, to: &str, mail: &Mail) -> Option<Handed> {
        let around = self.around().await.ok()?;
        let to = around.find(to)?;
        let by = around.find(&mail.from.session)?;
        let in_team = in_team(&by.session, &to.session)?;
        let from = self.changes.everyone().mail_from(by);
        let mail = TeamMail {
            id: Ulid::new().to_string(),
            mail: session::Mail {
                kind: (in_team == InTeam::Worker).then_some(MailKind::Lead),
                ..session::Mail::new(from, mail.text.clone())
            },
            wake: true,
            start: true,
        };
        let sent = tokio::time::timeout(SEND_WAIT, self.hand(&to.place, mail)).await;
        Some(sent.unwrap_or(Handed::Unknown))
    }

    async fn hand(&self, to: &Place, mail: TeamMail) -> Handed {
        let mut may_be_there = false;
        loop {
            match self.acting.mail(to, mail.clone()).await {
                Ok(_) => return Handed::Delivered,
                Err(ActError::Unknown) => may_be_there = true,
                Err(ActError::Offline { .. }) if may_be_there => {}
                Err(ActError::Offline { .. }) => return Handed::Offline,
                Err(ActError::Refused { .. }) if may_be_there => return Handed::Unknown,
                Err(ActError::Refused { message, .. }) => return Handed::Refused(message),
            }
            tokio::time::sleep(RESEND_AFTER).await;
        }
    }
}
