use serde::Serialize;

use crate::services::{Services, Slot};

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

impl Services {
    /// Every service as it is now; asks none of them.
    pub fn status(&self) -> Vec<ServiceStatus> {
        self.0.slots.iter().map(|slot| slot.status()).collect()
    }
}

impl Slot {
    fn status(&self) -> ServiceStatus {
        let sign_in = self.sign_in();
        let state = match &sign_in {
            None => ServiceState::Off,
            Some(sign_in) if sign_in.access_token.is_some() => ServiceState::Connected,
            Some(_) => ServiceState::SignInAgain,
        };
        let service = &self.service;
        let mut status = ServiceStatus {
            id: service.id.clone(),
            name: service.name.clone(),
            about: service.about.clone(),
            state,
            problem: None,
            account: None,
            sites: Vec::new(),
            listed_at: None,
            list_problem: None,
        };
        if let Some(sign_in) = sign_in {
            status.problem = sign_in.problem;
            status.account = sign_in.account;
            status.sites = sign_in.sites.unwrap_or_default();
            status.listed_at = sign_in.listed_at;
            status.list_problem = sign_in.list_problem;
        }
        status
    }
}
