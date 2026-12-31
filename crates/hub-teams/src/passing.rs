use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::push::{NoticeKind, SessionNotice};
use serde_json::Value;

use crate::act::ActError;
use crate::answers::{MAY_BE_DECIDED, request_id};
use crate::changes::again_if_lost;
use crate::live::Seen;
use crate::open::text_of;
use crate::session::{HandedBy, WaitsFor};
use crate::state::Inner;

#[cfg(test)]
mod tests;

const ASKED: &str = "The user is asked now. The answer goes straight to the worker, and you will \
     be told the outcome.";
const ALREADY_ASKED: &str = "The user is already being asked. Nothing was changed, and your note \
     was not added.";
const ONLY_THE_USERS: &str = "The user is already being asked. Only the user can answer this, and \
     you will not be told the outcome.";

fn needs_you(lead: &Seen) -> SessionNotice {
    let machine = &lead.place.machine;
    SessionNotice {
        machine: (machine != LOCAL).then(|| machine.clone()),
        session: lead.session.id.clone(),
        title: lead.session.title.clone(),
        kind: NoticeKind::NeedsYou,
        by_user: false,
        again: false,
        quota_until: None,
    }
}

impl Inner {
    pub(crate) async fn ask_user(&self, by: &str, args: &Value) -> ToolOutcome {
        match self.pass_on(by, args).await {
            Ok(said) => ToolOutcome::Ok(said.to_string()),
            Err(why) => ToolOutcome::Err(why),
        }
    }

    async fn pass_on(&self, by: &str, args: &Value) -> Result<&'static str, String> {
        let pair = self.lead_and_worker(by, args).await?;
        let id = request_id(args)?;
        let note = text_of(args, "note")?;
        if let Some(ask) = pair.worker.session.ask(id) {
            if ask.user_only {
                return Ok(ONLY_THE_USERS);
            }
            if ask.to == WaitsFor::User && ask.outcome.is_none() {
                return Ok(ALREADY_ASKED);
            }
        }
        let worker = &pair.worker.place;
        let ask = || {
            let note = note.clone();
            self.acting.ask_user(worker, id, HandedBy::Lead, note)
        };
        match again_if_lost(ask).await {
            Ok(()) => {
                self.decisions.lead_passed_on(worker, id);
                (self.notices.tell)(needs_you(&pair.lead));
                Ok(ASKED)
            }
            Err(ActError::Unknown) => Err(MAY_BE_DECIDED.to_string()),
            Err(why) => Err(why.to_string()),
        }
    }
}
