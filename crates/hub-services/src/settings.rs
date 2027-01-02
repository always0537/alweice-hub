use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use hub_live::tool::{
    AccountRef, Approved, Called, Decision, GivenAccount, Place, ServiceSwitches, ToolDef,
    ToolOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::accounts::Account;
use crate::app::OwnApp;
use crate::errors::ServiceError;
use crate::mcp::McpResult;
use crate::names::{has_prefix, named};
use crate::services::{Services, Slot, lock};
use crate::store::{self, SignIn};

const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";

const NOT_KEPT: &str =
    "Nothing was done: Alweice Hub could not save that the user allowed this. Try again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Setting {
    Off,
    Ask,
    Allow,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Allowed {
    pub(crate) machine: String,
    pub(crate) session: String,
    pub(crate) tool: String,
}

#[derive(Default)]
pub(crate) struct Known {
    pub(crate) account: Account,
    pub(crate) sign_in: Option<SignIn>,
    pub(crate) app: Option<OwnApp>,
    pub(crate) settings: HashMap<String, Setting>,
    pub(crate) allowed: HashSet<Allowed>,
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

    pub(crate) fn is_on(&self, machine: &str, place: &Place) -> bool {
        let switches = self.switches.get(machine);
        switches.map_or(self.account.starts_on, |switches| switches.is_on(place))
    }

    fn switches_on(&self, machine: &str) -> ServiceSwitches {
        let switches = self.switches.get(machine).cloned();
        switches.unwrap_or_else(|| ServiceSwitches::starting(self.account.starts_on))
    }

    pub(crate) fn list(&self) -> &[Value] {
        let tools = self.sign_in.as_ref().and_then(|s| s.tools.as_ref());
        tools.map_or(&[], |tools| tools.as_slice())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Switch {
    Agent {
        agent: String,
        on: bool,
    },
    Project {
        project: String,
        kind: String,
        on: Option<bool>,
    },
}

impl Switch {
    fn apply(&self, switches: &mut ServiceSwitches) {
        match self {
            Switch::Agent { agent, on } if *on == switches.starts_on => {
                switches.agents.remove(agent);
            }
            Switch::Agent { agent, on } => {
                switches.agents.insert(agent.clone(), *on);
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
    NoAccount,
    SameName,
    LastAccount,
    NoTool(String),
    Connected,
    NoClientSecret,
    Database(String),
}

fn usable(slot: &Slot, known: &Known) -> Vec<ToolDef> {
    named(slot.service.agent_prefix(), known.list())
        .into_iter()
        .filter(|tool| tool.unusable.is_none())
        .filter(|tool| known.setting(tool.own_name) != Setting::Off)
        .map(|tool| tool.def(&slot.service))
        .collect()
}

enum Verdict {
    Go {
        slot: Arc<Slot>,
        tool: String,
        sign_in: u64,
    },
    Ask,
    Refused(String),
}

impl Services {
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
        self.first_slots().iter().flat_map(tools).collect()
    }

    pub fn given(&self, machine: &str) -> Vec<GivenAccount> {
        self.refresh();
        let given = |slot: &Arc<Slot>| {
            let known = lock(&slot.known);
            known.sign_in.as_ref()?;
            Some(GivenAccount {
                service: slot.service.id.clone(),
                service_name: slot.service.name.clone(),
                account: AccountRef {
                    id: slot.id.clone(),
                    name: known.account.name.clone(),
                },
                about: known.account.about.clone(),
                tools: usable(slot, &known),
                switches: known.switches_on(machine),
            })
        };
        self.slots().iter().filter_map(given).collect()
    }

    pub fn has_project_switches(&self, machine: &str) -> bool {
        self.slots().iter().any(|slot| {
            let known = lock(&slot.known);
            let switches = known.switches.get(machine);
            switches.is_some_and(|switches| !switches.projects.is_empty())
        })
    }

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
            verdict = judge(false);
        }
        let (slot, tool) = match verdict {
            Verdict::Go { slot, tool, .. } => (slot, tool),
            Verdict::Ask => return Called::Ask,
            Verdict::Refused(why) => return Called::Done(ToolOutcome::Err(why)),
        };
        let service = &slot.service;
        Called::Done(match self.call(&slot.id, &tool, args).await {
            Ok(McpResult { content, is_error }) => ToolOutcome::Mcp { content, is_error },
            Err(e) => ToolOutcome::Err(e.message(&service.name)),
        })
    }

    pub fn decide(&self, machine: &str, session: &str, place: &Place, tool: &str) -> Decision {
        match self.judge(machine, session, place, tool, false) {
            Verdict::Go { .. } => Decision::Go,
            Verdict::Ask => Decision::Ask,
            Verdict::Refused(why) => Decision::Refused(why),
        }
    }

    pub fn changed(&self) -> watch::Receiver<u64> {
        self.0.changes.subscribe()
    }

    pub(crate) fn note_change(&self) {
        self.0.changes.send_modify(|changes| *changes += 1);
    }

    fn judge(
        &self,
        machine: &str,
        session: &str,
        place: &Place,
        name: &str,
        approved: bool,
    ) -> Verdict {
        let unknown = || Verdict::Refused(format!("Unknown tool: {name}"));
        let mut slots = self.first_slots().into_iter();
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
            store::allow(c, &slot.id, &allowed)?;
            lock(&slot.known).allowed.insert(allowed);
            services.note_change();
            Ok(())
        });
        kept.await
    }

    pub async fn set_tools(
        &self,
        account: &str,
        mut set: BTreeMap<String, Setting>,
    ) -> Result<(), NotSet> {
        let slot = self.slot(account).ok_or(NotSet::NoAccount)?;
        let (services, of) = (self.clone(), slot.clone());
        let done = self.write(&of, move |c| {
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
                store::save_setting(&tx, &slot.id, tool, *setting)?;
                store::clear_allowed_tool(&tx, &slot.id, tool)?;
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
        done.await
    }

    pub(crate) async fn set_switch(
        &self,
        account: &str,
        machine: String,
        switch: Switch,
    ) -> Result<(), NotSet> {
        let slot = self.slot(account).ok_or(NotSet::NoAccount)?;
        let (services, of) = (self.clone(), slot.clone());
        let done = self.write(&of, move |c| {
            let before = lock(&slot.known).switches_on(&machine);
            let mut after = before.clone();
            switch.apply(&mut after);
            if after == before {
                return Ok(Ok(()));
            }
            store::save_switch(c, &slot.id, &machine, &switch, before.starts_on)?;
            {
                let switches = &mut lock(&slot.known).switches;
                if after == ServiceSwitches::starting(after.starts_on) {
                    switches.remove(&machine);
                } else {
                    switches.insert(machine, after);
                }
            }
            services.note_change();
            services.tell();
            Ok(Ok(()))
        });
        done.await
    }

    pub(crate) fn tell(&self) {
        if let Some(bus) = self.0.bus.upgrade() {
            bus.publish("services.changed", None, json!({}));
        }
    }
}

#[cfg(test)]
mod tests;
