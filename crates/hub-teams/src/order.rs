use hub_live::tool::ToolOutcome;
use serde_json::Value;

use crate::act::ActError;
use crate::live::Seen;
use crate::open::TAKEN;
use crate::state::Inner;
use crate::tools::MAY_BE_DONE;

#[cfg(test)]
mod tests;

const NOT_YOURS: &str = "That is not one of your workers.";
const STOPPED: &str = "It is told to stop its turn. You get no report of a turn you stopped. \
     Give it more work with send_message.";
const ENDED: &str = "It is told to end. You get no report of this. Its conversation stays, and \
     send_message starts it again.";

#[derive(Debug, Clone, Copy)]
pub(crate) enum Order {
    Stop,
    End,
}

pub(crate) struct Pair {
    pub lead: Seen,
    pub worker: Seen,
}

impl Inner {
    pub(crate) async fn order(&self, by: &str, order: Order, args: &Value) -> ToolOutcome {
        let done = match self.lead_and_worker(by, args).await {
            Ok(Pair { worker, .. }) => match order {
                Order::Stop => self.acting.stop(&worker.place).await.map(|()| STOPPED),
                Order::End => self.acting.end(&worker.place).await.map(|()| ENDED),
            },
            Err(why) => return ToolOutcome::Err(why),
        };
        match done {
            Ok(done) => ToolOutcome::Ok(done.to_string()),
            Err(ActError::Unknown) => ToolOutcome::Err(MAY_BE_DONE.to_string()),
            Err(why) => ToolOutcome::Err(why.to_string()),
        }
    }

    pub(crate) async fn lead_and_worker(&self, by: &str, args: &Value) -> Result<Pair, String> {
        let Some(worker) = args["worker"].as_str() else {
            return Err("\"worker\" must be the id of one of your workers.".to_string());
        };
        let around = self.around().await.map_err(|e| e.to_string())?;
        let lead = around.find(by).filter(|by| by.session.lead.is_none());
        let lead = lead.ok_or(NOT_YOURS)?;
        if self.changes.why_not_its_team(lead).is_some() {
            return Err(TAKEN.to_string());
        }
        let mut all = self.live.all().into_iter();
        let worker = all.find(|seen| {
            seen.session.id == worker && seen.session.led_by() == Some(&lead.session.id)
        });
        Ok(Pair {
            lead: lead.clone(),
            worker: worker.ok_or(NOT_YOURS)?,
        })
    }
}
