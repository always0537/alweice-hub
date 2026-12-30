use std::collections::BTreeMap;

use hub_base::tool::ServiceSwitches;
use serde::Serialize;

use crate::app::ServiceApp;
use crate::names::{Unusable, named};
use crate::services::{Services, Slot, lock};
use crate::settings::{Known, Setting};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceState {
    /// Nobody is signed in.
    Off,
    Connected,
    /// The sign-in no longer works; [`ServiceStatus::problem`] says why.
    SignInAgain,
}

/// One service as the user sees it.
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
    /// Whose sign-in it is; `None` until it was read, or when it could not be.
    pub account: Option<String>,
    /// The addresses the sign-in reaches, without their `https://`.
    pub sites: Vec<String>,
    /// Unix seconds when the tools were last read.
    pub listed_at: Option<i64>,
    /// Why the tools could not be read since.
    pub list_problem: Option<String>,
}

/// A service with its tools, as the browsers get it.
#[derive(Debug, Serialize)]
pub(crate) struct ServiceView {
    #[serde(flatten)]
    status: ServiceStatus,
    tools: Vec<ToolView>,
    /// By the id of the machine; those without any are left out.
    switches: BTreeMap<String, ServiceSwitches>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolView {
    /// The tool's name at the service.
    name: String,
    title: Option<String>,
    description: String,
    read_only: bool,
    setting: Setting,
    unusable: Option<Unusable>,
}

impl Services {
    pub(crate) fn views(&self) -> Vec<ServiceView> {
        self.0.slots.iter().map(|slot| slot.view()).collect()
    }

    /// Every service as it is now; asks none of them.
    pub fn status(&self) -> Vec<ServiceStatus> {
        self.0
            .slots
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
        ServiceView {
            tools: tools.collect(),
            switches: known.switches.clone(),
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
            status.account = sign_in.account;
            status.sites = sign_in.sites.unwrap_or_default();
            status.listed_at = sign_in.listed_at;
            status.list_problem = sign_in.list_problem;
        }
        status
    }
}
