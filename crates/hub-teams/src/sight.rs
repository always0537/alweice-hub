use std::collections::HashMap;
use std::sync::Weak;
use std::time::Duration;

use async_trait::async_trait;
use hub_agent_base::agent_mcp::{
    ANSWER_WORKER, ASK_USER, CREATE_WORKER, END_WORKER, LIST_AGENTS, STOP_WORKER,
};
use hub_live::caller::OWN;
use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{Handed, InSight, InboxError, Mail, Reach, Reached, Sight};
use serde_json::Value;

use crate::letters::{InTeam, in_team};
use crate::live::Seen;
use crate::order::Order;
use crate::session::Session;
use crate::state::Inner;

pub(crate) mod run_elsewhere;
#[cfg(test)]
mod tests;

use run_elsewhere::RunElsewhere;

pub(crate) struct TeamSight(pub Weak<Inner>);

pub fn sees(by: Option<&Session>, other: &Session) -> bool {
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

pub struct Around {
    pub names: HashMap<String, String>,
    pub own: Vec<Seen>,
    run_elsewhere: RunElsewhere,
}

impl Around {
    pub fn find(&self, session: &str) -> Option<&Seen> {
        self.own.iter().find(|seen| seen.session.id == session)
    }

    fn in_sight(&self, seen: &Seen, by: Option<&Session>) -> Option<InSight> {
        let (machine, session) = (&seen.place.machine, &seen.session);
        let machine_name = self.names.get(machine)?.clone();
        let by = by.and_then(|by| Some((&by.id, in_team(by, session)?)));
        let unread = by.and_then(|(by, _)| session.unread.get(by));
        let in_team = by.map(|(_, in_team)| in_team);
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
            is_worker: in_team == Some(InTeam::Worker),
            is_lead: in_team == Some(InTeam::Lead),
            unread: unread.copied().unwrap_or_default(),
            is_run_elsewhere: self.run_elsewhere.has(session),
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
        let run_elsewhere = RunElsewhere::among(&own, &self.own.id);
        own.retain(|seen| is_own(seen, launched.get(&seen.place.machine)));
        Ok(Around {
            names,
            own,
            run_elsewhere,
        })
    }
}

#[async_trait]
impl Sight for TeamSight {
    async fn seen_by(&self, session: &str) -> Result<Vec<InSight>, InboxError> {
        let teams = self.0.upgrade().ok_or(InboxError::ShuttingDown)?;
        let around = teams.around().await?;
        let by = around.find(session).map(|seen| &seen.session);
        let seen = around.own.iter().filter(|seen| sees(by, &seen.session));
        Ok(seen.filter_map(|seen| around.in_sight(seen, by)).collect())
    }

    async fn reach(&self, machine: &str, within: Duration) -> Reached {
        match self.0.upgrade() {
            Some(teams) => teams.reach(machine, Some(within)).await,
            None => Reached::Offline,
        }
    }

    async fn send(&self, to: &str, mail: &Mail, within: Duration) -> Option<Handed> {
        self.0.upgrade()?.send(to, mail, within).await
    }

    async fn call(&self, session: &str, tool: &str, args: &Value) -> Option<ToolOutcome> {
        let teams = self.0.upgrade()?;
        match tool {
            LIST_AGENTS => Some(teams.list_agents().await),
            CREATE_WORKER => Some(teams.create_worker(session, args).await),
            STOP_WORKER => Some(teams.order(session, Order::Stop, args).await),
            END_WORKER => Some(teams.order(session, Order::End, args).await),
            ANSWER_WORKER => Some(teams.answer_worker(session, args).await),
            ASK_USER => Some(teams.ask_user(session, args).await),
            _ => None,
        }
    }
}
