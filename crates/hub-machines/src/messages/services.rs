//! A call of a service's tool by the agent of a session here that another Hub owns (PRD-72 I6): the
//! owner decides about it and does it, by its own sign-in and settings. Asking the user is done on
//! this machine, between two requests: none is open while they think.

use hub_base::tool::{Approved, Called, Decision, Place, ToolOutcome};
use serde::Deserialize;
use serde_json::{Value, json};

use super::requests::{Answer, Unanswered};
use super::{Messages, OWNER_AWAY};
use crate::machines::MachineId;

pub(super) const CALL_SERVICE: &str = "call_service";

const UNKNOWN: &str = "It is not known whether this was done. Check before trying again.";
const UNREADABLE: &str = "This call could not be read. Update Alweice Hub on this machine.";

/// The arguments of a `call_service`.
#[derive(Deserialize)]
struct Request {
    tool: String,
    #[serde(default)]
    arguments: Value,
    approved: Option<Approved>,
    /// Only what would be done is asked for.
    #[serde(default)]
    decide: bool,
    from: Place,
}

impl Messages {
    /// Has the Hub that owns `session` do a call for its agent at `from`.
    pub async fn call_service(
        &self,
        session: &str,
        from: &Place,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called {
        let args = json!({"tool": tool, "arguments": args, "approved": approved, "from": from});
        let told = |why: &str| Called::Done(ToolOutcome::Err(why.to_string()));
        match self.ask_owner(session, CALL_SERVICE, args).await {
            Some(Ok(Answer::Done(outcome))) => Called::Done(outcome),
            Some(Ok(Answer::Ask)) => Called::Ask,
            Some(Ok(Answer::Go) | Err(Unanswered::Taken)) => told(UNKNOWN),
            Some(Err(Unanswered::NoRelay | Unanswered::NotTaken)) | None => told(OWNER_AWAY),
        }
    }

    /// Asks the Hub that owns `session` what it would do with a call.
    pub async fn decide_service(&self, session: &str, from: &Place, tool: &str) -> Decision {
        let args = json!({"tool": tool, "decide": true, "from": from});
        match self.ask_owner(session, CALL_SERVICE, args).await {
            Some(Ok(Answer::Go)) => Decision::Go,
            Some(Ok(Answer::Ask)) => Decision::Ask,
            Some(Ok(Answer::Done(ToolOutcome::Err(why)))) => Decision::Refused(why),
            Some(Ok(Answer::Done(_)) | Err(_)) | None => Decision::Unreachable,
        }
    }

    /// Does the `call_service` of `session` on `machine`, which is this Hub's own; `None` when there
    /// is nothing to answer.
    pub(super) async fn do_service(
        &self,
        machine: &MachineId,
        session: &str,
        args: Value,
    ) -> Option<Answer> {
        let calls = self.services.calls()?;
        let Ok(request) = serde_json::from_value::<Request>(args) else {
            return Some(Answer::Done(ToolOutcome::Err(UNREADABLE.to_string())));
        };
        let (tool, from) = (&request.tool, &request.from);
        if request.decide {
            return match calls.decide(machine, session, from, tool).await {
                Decision::Go => Some(Answer::Go),
                Decision::Ask => Some(Answer::Ask),
                Decision::Refused(why) => Some(Answer::Done(ToolOutcome::Err(why))),
                Decision::Unreachable => None,
            };
        }
        let made = calls.call(
            machine,
            session,
            from,
            tool,
            request.arguments,
            request.approved,
        );
        Some(match made.await {
            Called::Done(outcome) => Answer::Done(outcome),
            Called::Ask => Answer::Ask,
        })
    }
}
