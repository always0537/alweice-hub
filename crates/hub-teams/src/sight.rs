use std::collections::HashMap;
use std::sync::Weak;

use async_trait::async_trait;
use hub_agent_base::agent_mcp::{CREATE_WORKER, END_WORKER, LIST_AGENTS, STOP_WORKER};
use hub_live::caller::OWN;
use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{InSight, InboxError, Reach, Sight};
use hub_machines::push::{NoticeGate, SessionNotice};
use serde_json::Value;

use crate::live::Seen;
use crate::order::Order;
use crate::session::Session;
use crate::state::Inner;

#[cfg(test)]
mod tests;

pub(crate) struct TeamSight(pub Weak<Inner>);

pub(crate) fn sees(by: Option<&Session>, other: &Session) -> bool {
    let of_other = other.led_by();
    let Some(by) = by else {
        return of_other.is_none();
    };
    match by.led_by() {
        None => of_other.is_none_or(|lead| lead == by.id),
        Some(lead) => other.id == lead || of_other == Some(lead),
    }
}

pub(crate) fn is_own(seen: &Seen, launched: Option<&HashMap<String, String>>) -> bool {
    let session = &seen.session;
    let Some(owner) = &session.owner else {
        return true;
    };
    if seen.place.machine == LOCAL {
        return owner == OWN;
    }
    launched.and_then(|launched| launched.get(&session.id)) == Some(owner)
}

pub(crate) struct Around {
    pub names: HashMap<String, String>,
    pub own: Vec<Seen>,
}

impl Around {
    pub(crate) fn find(&self, session: &str) -> Option<&Seen> {
        self.own.iter().find(|seen| seen.session.id == session)
    }

    fn in_sight(&self, seen: &Seen) -> Option<InSight> {
        let (machine, session) = (&seen.place.machine, &seen.session);
        let machine_name = self.names.get(machine)?.clone();
        Some(InSight {
            id: session.id.clone(),
            title: session.title.clone(),
            agent_name: session.agent_name.clone(),
            cwd: session.cwd.clone(),
            updated_at: session.updated_at,
            reach: match &session.owner {
                _ if !seen.is_online => Reach::Offline,
                Some(_) => Reach::Running,
                None => Reach::Ended,
            },
            on: (machine != LOCAL).then(|| machine.clone()),
            machine_name,
        })
    }
}

impl Inner {
    pub(crate) async fn around(&self) -> Result<Around, InboxError> {
        self.follower.caught_up().await;
        if !self.live.is_whole(LOCAL) {
            let why = "the sessions of this machine could not be read";
            return Err(InboxError::Internal(why.to_string()));
        }
        let mut names = HashMap::from([(LOCAL.to_string(), self.own.machine.clone())]);
        let mut launched = HashMap::new();
        for machine in self.hubs.machines() {
            let on_machine = self.hubs.owners_on(&machine.id).await;
            launched.insert(machine.id.clone(), on_machine);
            names.insert(machine.id, machine.name);
        }
        let mut own = self.live.all();
        own.retain(|seen| is_own(seen, launched.get(&seen.place.machine)));
        Ok(Around { names, own })
    }
}

#[async_trait]
impl Sight for TeamSight {
    async fn seen_by(&self, session: &str) -> Result<Vec<InSight>, InboxError> {
        let teams = self.0.upgrade().ok_or(InboxError::ShuttingDown)?;
        let around = teams.around().await?;
        let by = around.find(session).map(|seen| &seen.session);
        let seen = around.own.iter().filter(|seen| sees(by, &seen.session));
        Ok(seen.filter_map(|seen| around.in_sight(seen)).collect())
    }

    async fn call(&self, session: &str, tool: &str, args: &Value) -> Option<ToolOutcome> {
        let teams = self.0.upgrade().filter(|teams| teams.is_on)?;
        match tool {
            LIST_AGENTS => Some(teams.list_agents().await),
            CREATE_WORKER => Some(teams.create_worker(session, args).await),
            STOP_WORKER => Some(teams.order(session, Order::Stop, args).await),
            END_WORKER => Some(teams.order(session, Order::End, args).await),
            _ => None,
        }
    }
}

pub(crate) struct OpenGate;

#[async_trait]
impl NoticeGate for OpenGate {
    async fn lets_through(&self, _notice: &SessionNotice) -> bool {
        true
    }
}
