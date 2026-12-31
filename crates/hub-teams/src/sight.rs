use std::collections::HashMap;
use std::sync::Weak;

use async_trait::async_trait;
use hub_agent_base::agent_mcp::LIST_AGENTS;
use hub_live::caller::OWN;
use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{InSight, InboxError, Reach, Sight};
use hub_machines::push::{NoticeGate, SessionNotice};
use serde_json::Value;

use crate::live::Seen;
use crate::session::Session;
use crate::state::Inner;

#[cfg(test)]
mod tests;

pub(crate) struct TeamSight(pub Weak<Inner>);

fn lead_of(session: &Session) -> Option<&str> {
    session.lead.as_ref().map(|lead| lead.session.as_str())
}

pub(crate) fn sees(by: Option<&Session>, other: &Session) -> bool {
    let of_other = lead_of(other);
    let Some(by) = by else {
        return of_other.is_none();
    };
    match lead_of(by) {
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

struct Others {
    names: HashMap<String, String>,
    owners: HashMap<String, HashMap<String, String>>,
}

impl Others {
    fn is_own(&self, seen: &Seen) -> bool {
        is_own(seen, self.owners.get(&seen.place.machine))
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

#[async_trait]
impl Sight for TeamSight {
    async fn seen_by(&self, session: &str) -> Result<Vec<InSight>, InboxError> {
        let teams = self.0.upgrade().ok_or(InboxError::ShuttingDown)?;
        teams.follower.caught_up().await;
        if !teams.live.is_whole(LOCAL) {
            let why = "the sessions of this machine could not be read";
            return Err(InboxError::Internal(why.to_string()));
        }
        let mut others = Others {
            names: HashMap::from([(LOCAL.to_string(), teams.own.machine.clone())]),
            owners: HashMap::new(),
        };
        for machine in teams.hubs.machines() {
            let owners = teams.hubs.owners_on(&machine.id).await;
            others.owners.insert(machine.id.clone(), owners);
            others.names.insert(machine.id, machine.name);
        }
        let mut all = teams.live.all();
        all.retain(|seen| others.is_own(seen));
        let by = all.iter().find(|seen| seen.session.id == session);
        let by = by.map(|seen| &seen.session);
        let seen = all.iter().filter(|seen| sees(by, &seen.session));
        Ok(seen.filter_map(|seen| others.in_sight(seen)).collect())
    }

    async fn call(&self, _session: &str, tool: &str, _args: &Value) -> Option<ToolOutcome> {
        let teams = self.0.upgrade().filter(|teams| teams.is_on)?;
        match tool {
            LIST_AGENTS => Some(teams.list_agents().await),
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
