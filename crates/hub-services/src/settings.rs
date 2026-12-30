//! What the user lets the agents do: a setting for each tool, where a whole service is off, and what
//! they allowed for a whole session. Every call is decided here, by how things are at that moment.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use hub_base::tool::{
    Approved, Called, Decision, GivenService, Place, ServiceSwitches, ToolDef, ToolOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::errors::ServiceError;
use crate::mcp::McpResult;
use crate::names::{has_prefix, named};
use crate::services::{Services, Slot, lock};
use crate::store::{self, SignIn};

const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";

const NOT_KEPT: &str =
    "Nothing was done: Alweice Hub could not save that the user allowed this. Try again.";

/// What becomes of a call of a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Setting {
    /// No agent gets it.
    Off,
    /// The user is asked each time.
    Ask,
    Allow,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Allowed {
    /// The id of the machine the session runs on; `local` is this one.
    pub(crate) machine: String,
    pub(crate) session: String,
    /// The tool's name at the service.
    pub(crate) tool: String,
}

/// What is known of a service, the same as in the database: whoever changes it holds the database
/// and writes there first.
#[derive(Default)]
pub(crate) struct Known {
    pub(crate) sign_in: Option<SignIn>,
    pub(crate) app_client_id: Option<String>,
    /// By the tool's name at the service, also for tools it does not have now; the others are
    /// allowed.
    pub(crate) settings: HashMap<String, Setting>,
    pub(crate) allowed: HashSet<Allowed>,
    /// By the id of the machine; only those with any.
    pub(crate) switches: BTreeMap<String, ServiceSwitches>,
}

impl Known {
    pub(crate) fn is_connected(&self) -> bool {
        let sign_in = self.sign_in.as_ref();
        sign_in.is_some_and(|sign_in| sign_in.access_token.is_some())
    }

    pub(crate) fn setting(&self, tool: &str) -> Setting {
        self.settings.get(tool).copied().unwrap_or(Setting::Allow)
    }

    /// Whether the service is on for an agent at `place` on `machine`.
    fn is_on(&self, machine: &str, place: &Place) -> bool {
        let switches = self.switches.get(machine);
        switches.is_none_or(|switches| switches.is_on(place))
    }

    pub(crate) fn list(&self) -> &[Value] {
        let tools = self.sign_in.as_ref().and_then(|s| s.tools.as_ref());
        tools.map_or(&[], |tools| tools.as_slice())
    }
}

/// One change of where a service is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Switch {
    Agent {
        agent: String,
        on: bool,
    },
    Project {
        project: String,
        kind: String,
        /// `None` is as it is for each agent.
        on: Option<bool>,
    },
}

impl Switch {
    fn apply(&self, switches: &mut ServiceSwitches) {
        match self {
            Switch::Agent { agent, on: true } => {
                switches.off.remove(agent);
            }
            Switch::Agent { agent, on: false } => {
                switches.off.insert(agent.clone());
            }
            Switch::Project { project, kind, on } => {
                let kinds = switches.projects.entry(project.clone()).or_default();
                match on {
                    Some(on) => kinds.insert(kind.clone(), *on),
                    None => kinds.remove(kind),
                };
                if kinds.is_empty() {
                    switches.projects.remove(project);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotSet {
    NoService,
    NoTool(String),
    Connected,
    /// Why the database did not do what it was asked; only for the log.
    Database(String),
}

/// The tools of the service of `slot` that are not turned off, wherever the agent is.
fn usable(slot: &Slot, known: &Known) -> Vec<ToolDef> {
    named(slot.service.agent_prefix(), known.list())
        .into_iter()
        .filter(|tool| tool.unusable.is_none())
        .filter(|tool| known.setting(tool.own_name) != Setting::Off)
        .map(|tool| tool.def(&slot.service))
        .collect()
}

/// What comes of a call as things are now.
enum Verdict {
    Go {
        slot: Arc<Slot>,
        /// The tool's name at the service.
        tool: String,
        /// The [`SignIn::number`] it was decided with.
        sign_in: u64,
    },
    Ask,
    /// With what the agent is told.
    Refused(String),
}

impl Services {
    /// The tools an agent that starts now at `place` on `machine` gets, those of a sign-in that no
    /// longer works too: once the user signed in again they work without another start. Has the lists
    /// read again for the next start.
    pub fn tools(&self, machine: &str, place: &Place) -> Vec<ToolDef> {
        self.refresh();
        let tools = |slot: &Arc<Slot>| {
            let known = lock(&slot.known);
            if known.is_on(machine, place) {
                usable(slot, &known)
            } else {
                Vec::new()
            }
        };
        self.0.slots.iter().flat_map(tools).collect()
    }

    /// The tools for a session that starts on `machine`, another one than this: that machine knows
    /// where the agent is, so it gets the switches along with them. One entry for each service
    /// somebody signed in to. Has the lists read again as [`Services::tools`] does.
    pub fn given(&self, machine: &str) -> Vec<GivenService> {
        self.refresh();
        let given = |slot: &Arc<Slot>| {
            let known = lock(&slot.known);
            known.sign_in.as_ref()?;
            Some(GivenService {
                tools: usable(slot, &known),
                switches: known.switches.get(machine).cloned().unwrap_or_default(),
            })
        };
        self.0.slots.iter().filter_map(given).collect()
    }

    /// Whether any service is on or off for a project on `machine`: without one, the project of an
    /// agent that starts there changes nothing.
    pub fn has_project_switches(&self, machine: &str) -> bool {
        self.0.slots.iter().any(|slot| {
            let known = lock(&slot.known);
            let switches = known.switches.get(machine);
            switches.is_some_and(|switches| !switches.projects.is_empty())
        })
    }

    /// Does one call for an agent in `session` at `place` on `machine`, which knows the tool as
    /// `tool`, or says that the user has to be asked first.
    pub async fn call_as(
        &self,
        machine: &str,
        session: &str,
        place: &Place,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called {
        let judge = |approved| self.judge(machine, session, place, tool, approved);
        let mut verdict = judge(approved.is_some());
        if approved == Some(Approved::Session)
            && let Verdict::Go {
                slot,
                tool,
                sign_in,
            } = &verdict
        {
            let allowed = Allowed {
                machine: machine.to_string(),
                session: session.to_string(),
                tool: tool.clone(),
            };
            if let Err(e) = self.allow(slot, *sign_in, allowed).await {
                self.internal(e);
                return Called::Done(ToolOutcome::Err(NOT_KEPT.to_string()));
            }
            // The user may have turned it off meanwhile. What they said counts only if it was kept.
            verdict = judge(false);
        }
        let (slot, tool) = match verdict {
            Verdict::Go { slot, tool, .. } => (slot, tool),
            Verdict::Ask => return Called::Ask,
            Verdict::Refused(why) => return Called::Done(ToolOutcome::Err(why)),
        };
        let service = &slot.service;
        Called::Done(match self.call(&service.id, &tool, args).await {
            Ok(McpResult { content, is_error }) => ToolOutcome::Mcp { content, is_error },
            Err(e) => ToolOutcome::Err(e.message(&service.name)),
        })
    }

    /// What [`Services::call_as`] would do without an approval. Asks no service.
    pub fn decide(&self, machine: &str, session: &str, place: &Place, tool: &str) -> Decision {
        match self.judge(machine, session, place, tool, false) {
            Verdict::Go { .. } => Decision::Go,
            Verdict::Ask => Decision::Ask,
            Verdict::Refused(why) => Decision::Refused(why),
        }
    }

    /// Goes up by one when a setting, a switch, a sign-in or what is allowed for a session
    /// changes.
    pub fn changed(&self) -> watch::Receiver<u64> {
        self.0.changes.subscribe()
    }

    pub(crate) fn note_change(&self) {
        self.0.changes.send_modify(|changes| *changes += 1);
    }

    /// The sign-in comes before the setting: a user asked about a call that cannot be made would be
    /// asked again after signing in. Neither an approval nor what a tool is set to turns on a service
    /// that is off.
    fn judge(
        &self,
        machine: &str,
        session: &str,
        place: &Place,
        name: &str,
        approved: bool,
    ) -> Verdict {
        let unknown = || Verdict::Refused(format!("Unknown tool: {name}"));
        let mut slots = self.0.slots.iter();
        let Some(slot) = slots.find(|slot| has_prefix(slot.service.agent_prefix(), name)) else {
            return unknown();
        };
        let refused = |e: ServiceError| Verdict::Refused(e.message(&slot.service.name));
        let known = lock(&slot.known);
        let leaving = slot.leaving.load(Ordering::SeqCst) > 0;
        let Some(sign_in) = known.sign_in.as_ref().filter(|_| !leaving) else {
            return refused(ServiceError::NotConnected);
        };
        if sign_in.access_token.is_none() {
            return refused(ServiceError::SignInAgain);
        }
        if !known.is_on(machine, place) {
            let name = &slot.service.name;
            let why = format!("The user turned {name} off for this session in Alweice Hub.");
            return Verdict::Refused(why);
        }
        let number = sign_in.number;
        let mut tools = named(slot.service.agent_prefix(), known.list()).into_iter();
        let Some(tool) = tools.find(|tool| tool.name == name && tool.unusable.is_none()) else {
            return unknown();
        };
        let tool = tool.own_name.to_string();
        let is_allowed = || {
            known.allowed.contains(&Allowed {
                machine: machine.to_string(),
                session: session.to_string(),
                tool: tool.clone(),
            })
        };
        match known.setting(&tool) {
            Setting::Off => return Verdict::Refused(TURNED_OFF.to_string()),
            Setting::Ask if !approved && !is_allowed() => return Verdict::Ask,
            Setting::Ask | Setting::Allow => {}
        }
        Verdict::Go {
            slot: slot.clone(),
            tool,
            sign_in: number,
        }
    }

    /// Keeps what the user allowed, unless the service is no longer signed in to as it was then
    /// (`sign_in`): it was for that account.
    async fn allow(&self, slot: &Arc<Slot>, sign_in: u64, allowed: Allowed) -> Result<(), String> {
        let (services, slot) = (self.clone(), slot.clone());
        let kept = self.0.db.call(move |c| {
            {
                let known = lock(&slot.known);
                let now = known.sign_in.as_ref().map(|sign_in| sign_in.number);
                if now != Some(sign_in) || known.allowed.contains(&allowed) {
                    return Ok(());
                }
            }
            store::allow(c, &slot.service.id, &allowed)?;
            lock(&slot.known).allowed.insert(allowed);
            services.note_change();
            Ok(())
        });
        kept.await
    }

    /// Changes the settings of some tools of `service`, by their names there: all or none. What was
    /// allowed for a session of a tool that gets another setting is over.
    pub async fn set_tools(
        &self,
        service: &str,
        mut set: BTreeMap<String, Setting>,
    ) -> Result<(), NotSet> {
        let slot = self.slot(service).ok_or(NotSet::NoService)?;
        let services = self.clone();
        let done = self.0.db.call(move |c| {
            {
                let known = lock(&slot.known);
                let has = |name: &String| known.list().iter().any(|tool| tool["name"] == **name);
                if let Some(name) = set.keys().find(|name| !has(name)) {
                    return Ok(Err(NotSet::NoTool(name.clone())));
                }
                set.retain(|tool, setting| known.setting(tool) != *setting);
            }
            if set.is_empty() {
                return Ok(Ok(()));
            }
            let tx = c.transaction()?;
            for (tool, setting) in &set {
                store::save_setting(&tx, &slot.service.id, tool, *setting)?;
                store::clear_allowed_tool(&tx, &slot.service.id, tool)?;
            }
            tx.commit()?;
            {
                let mut known = lock(&slot.known);
                known.allowed.retain(|a| !set.contains_key(&a.tool));
                known.settings.extend(set);
            }
            services.note_change();
            services.tell();
            Ok(Ok(()))
        });
        done.await.unwrap_or_else(|e| Err(NotSet::Database(e)))
    }

    /// Turns `service` on or off for an agent or a project on `machine`. What was allowed for a
    /// session stays.
    pub(crate) async fn set_switch(
        &self,
        service: &str,
        machine: String,
        switch: Switch,
    ) -> Result<(), NotSet> {
        let slot = self.slot(service).ok_or(NotSet::NoService)?;
        let services = self.clone();
        let done = self.0.db.call(move |c| {
            let before = lock(&slot.known).switches.get(&machine).cloned();
            let before = before.unwrap_or_default();
            let mut after = before.clone();
            switch.apply(&mut after);
            if after == before {
                return Ok(());
            }
            store::save_switch(c, &slot.service.id, &machine, &switch)?;
            {
                let switches = &mut lock(&slot.known).switches;
                if after == ServiceSwitches::default() {
                    switches.remove(&machine);
                } else {
                    switches.insert(machine, after);
                }
            }
            services.note_change();
            services.tell();
            Ok(())
        });
        done.await.map_err(NotSet::Database)
    }

    /// Tells the browsers to read the services again.
    pub(crate) fn tell(&self) {
        if let Some(bus) = self.0.bus.upgrade() {
            bus.publish("services.changed", None, json!({}));
        }
    }
}

#[cfg(test)]
mod tests;
