use std::collections::BTreeMap;

use hub_live::tool::ServiceSwitches;
use serde::Serialize;

use crate::app::ServiceApp;
use crate::names::{Unusable, named};
use crate::services::{Services, Slot, lock};
use crate::settings::{Known, Setting};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceState {
    Off,
    Connected,
    SignInAgain,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub id: String,
    pub name: String,
    pub about: String,
    pub sign_in_hint: Option<String>,
    pub app: Option<ServiceApp>,
    pub state: ServiceState,
    pub problem: Option<String>,
    pub account: Option<String>,
    pub sites: Vec<String>,
    pub listed_at: Option<i64>,
    pub list_problem: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ServiceView {
    #[serde(flatten)]
    status: ServiceStatus,
    tools: Vec<ToolView>,
    switches: BTreeMap<String, SwitchesView>,
}

#[derive(Debug, Serialize)]
struct SwitchesView {
    off: Vec<String>,
    projects: BTreeMap<String, BTreeMap<String, bool>>,
}

impl SwitchesView {
    fn of(switches: &ServiceSwitches) -> SwitchesView {
        let off = switches.agents.iter().filter(|(_, on)| !**on);
        SwitchesView {
            off: off.map(|(agent, _)| agent.clone()).collect(),
            projects: switches.projects.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolView {
    name: String,
    title: Option<String>,
    description: String,
    read_only: bool,
    setting: Setting,
    unusable: Option<Unusable>,
}

impl Services {
    pub(crate) fn views(&self) -> Vec<ServiceView> {
        self.first_slots().iter().map(|slot| slot.view()).collect()
    }

    pub fn status(&self) -> Vec<ServiceStatus> {
        self.first_slots()
            .iter()
            .map(|slot| slot.status(&lock(&slot.known)))
            .collect()
    }
}

impl Slot {
    pub(crate) fn view(&self) -> ServiceView {
        let known = lock(&self.known);
        let tools = named(self.service.agent_prefix(), known.list()).into_iter();
        let tools = tools.map(|tool| ToolView {
            name: tool.own_name.to_string(),
            title: tool.title().map(str::to_string),
            description: tool.description().to_string(),
            read_only: tool.is_read_only(),
            setting: known.setting(tool.own_name),
            unusable: tool.unusable,
        });
        let switches = known.switches.iter();
        let switches = switches.map(|(machine, set)| (machine.clone(), SwitchesView::of(set)));
        ServiceView {
            tools: tools.collect(),
            switches: switches.collect(),
            status: self.status(&known),
        }
    }

    fn status(&self, known: &Known) -> ServiceStatus {
        let state = match &known.sign_in {
            None => ServiceState::Off,
            Some(_) if known.is_connected() => ServiceState::Connected,
            Some(_) => ServiceState::SignInAgain,
        };
        let service = &self.service;
        let mut status = ServiceStatus {
            id: service.id.clone(),
            name: service.name.clone(),
            about: service.about.clone(),
            sign_in_hint: service.sign_in_hint.clone(),
            app: self.app(known),
            state,
            problem: None,
            account: None,
            sites: Vec::new(),
            listed_at: None,
            list_problem: None,
        };
        if let Some(sign_in) = known.sign_in.clone() {
            status.problem = sign_in.problem;
            status.account = sign_in.signed_in_as;
            status.sites = sign_in.sites.unwrap_or_default();
            status.listed_at = sign_in.listed_at;
            status.list_problem = sign_in.list_problem;
        }
        status
    }
}

#[cfg(test)]
mod tests;
