use std::collections::BTreeMap;
use std::sync::Arc;

use hub_live::tool::ServiceSwitches;
use serde::Serialize;

use crate::app::ServiceApp;
use crate::names::{Unusable, named};
use crate::service::Service;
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
pub struct AccountStatus {
    pub id: String,
    pub name: String,
    pub about: String,
    pub starts_on: bool,
    pub app: Option<ServiceApp>,
    pub state: ServiceState,
    pub problem: Option<String>,
    pub signed_in_as: Option<String>,
    pub sites: Vec<String>,
    pub listed_at: Option<i64>,
    pub list_problem: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServiceView {
    id: String,
    name: String,
    about: String,
    sign_in_hint: Option<String>,
    can_add: bool,
    accounts: Vec<AccountView>,
}

#[derive(Debug, Serialize)]
pub(crate) struct AccountView {
    #[serde(flatten)]
    status: AccountStatus,
    tools: Vec<ToolView>,
    switches: BTreeMap<String, SwitchesView>,
}

#[derive(Debug, Serialize)]
struct SwitchesView {
    agents: BTreeMap<String, bool>,
    projects: BTreeMap<String, BTreeMap<String, bool>>,
}

impl From<&ServiceSwitches> for SwitchesView {
    fn from(switches: &ServiceSwitches) -> SwitchesView {
        SwitchesView {
            agents: switches.agents.clone(),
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

impl ServiceView {
    fn of(accounts: &[Arc<Slot>]) -> ServiceView {
        let was_signed_in = |slot: &Arc<Slot>| lock(&slot.known).account.signed_in_once;
        let Service {
            id,
            name,
            about,
            sign_in_hint,
            ..
        } = accounts[0].service.clone();
        ServiceView {
            id,
            name,
            about,
            sign_in_hint,
            can_add: accounts.iter().any(was_signed_in),
            accounts: accounts.iter().map(|slot| slot.view()).collect(),
        }
    }
}

impl Services {
    pub(crate) fn views(&self) -> Vec<ServiceView> {
        let slots = self.slots();
        let services = slots.chunk_by(|a, b| a.service.id == b.service.id);
        services.map(ServiceView::of).collect()
    }

    pub fn status(&self) -> Vec<AccountStatus> {
        let slots = self.slots().into_iter();
        slots.map(|slot| slot.status(&lock(&slot.known))).collect()
    }
}

impl Slot {
    pub(crate) fn view(&self) -> AccountView {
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
        let switches = switches.map(|(machine, set)| (machine.clone(), set.into()));
        AccountView {
            tools: tools.collect(),
            switches: switches.collect(),
            status: self.status(&known),
        }
    }

    fn status(&self, known: &Known) -> AccountStatus {
        let state = match &known.sign_in {
            None => ServiceState::Off,
            Some(_) if known.is_connected() => ServiceState::Connected,
            Some(_) => ServiceState::SignInAgain,
        };
        let account = known.account.clone();
        let mut status = AccountStatus {
            id: account.id,
            name: account.name,
            about: account.about,
            starts_on: account.starts_on,
            app: self.app(known),
            state,
            problem: None,
            signed_in_as: None,
            sites: Vec::new(),
            listed_at: None,
            list_problem: None,
        };
        if let Some(sign_in) = known.sign_in.clone() {
            status.problem = sign_in.problem;
            status.signed_in_as = sign_in.signed_in_as;
            status.sites = sign_in.sites.unwrap_or_default();
            status.listed_at = sign_in.listed_at;
            status.list_problem = sign_in.list_problem;
        }
        status
    }
}

#[cfg(test)]
mod tests;
