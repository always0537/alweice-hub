use std::sync::Arc;

use hub_base::testing::PartCore;

use super::{FakeService, start, state_of};
use crate::app::{EnteredApp, OwnApp};
use crate::errors::SignInError;
use crate::secret::Secret;
use crate::service::Service;
use crate::services::{Services, Slot, lock};
use crate::settings::NotSet;
use crate::sign_in::Returned;
use crate::{Hooks, ServicesState};

pub(crate) const CLIENT_SECRET: &str = "fake+secret/1&2=3";

const BROWSER: &str = "browser";

pub(crate) struct OneService {
    pub(crate) core: PartCore<ServicesState, Hooks>,
    pub(crate) fake: FakeService,
}

pub(crate) fn own_app(service: Service) -> Service {
    Service {
        app_hint: Some("There.".to_string()),
        ..service
    }
}

pub(crate) fn app_with_secret(service: Service) -> Service {
    Service {
        app_secret: true,
        ..own_app(service)
    }
}

impl OneService {
    pub(crate) fn start(service: impl FnOnce(&FakeService) -> Service) -> OneService {
        let fake = FakeService::start();
        let core = start(Hooks {
            services: Some(vec![service(&fake)]),
            ..Hooks::default()
        });
        OneService { core, fake }
    }

    pub(crate) fn with_app_secret() -> OneService {
        OneService::start(|fake| app_with_secret(fake.service()))
    }

    pub(crate) fn services(&self) -> Services {
        self.core.state().services.clone()
    }

    pub(crate) fn slot(&self) -> Arc<Slot> {
        self.services().0.slots[0].clone()
    }

    pub(crate) fn kept_app(&self) -> Option<OwnApp> {
        lock(&self.slot().known).app.clone()
    }

    pub(crate) fn enter(&self, client_id: &str, client_secret: Option<&str>) -> Result<(), NotSet> {
        let entered = EnteredApp {
            client_id: client_id.to_string(),
            client_secret: client_secret.map(|secret| Secret(secret.to_string())),
        };
        let (services, slot) = (self.services(), self.slot());
        self.core.rt.block_on(services.set_app(&slot, entered))
    }

    pub(crate) fn connect(&self) -> Result<String, SignInError> {
        let (services, slot) = (self.services(), self.slot());
        let connect = services.connect(&slot, "http://localhost", BROWSER.to_string());
        self.core.rt.block_on(connect)
    }

    pub(crate) fn come_back(&self, url: &str) -> Result<(), SignInError> {
        let code = Returned::Code(Secret(self.fake.authorize(url)));
        self.come_back_with(url, None, code)
    }

    pub(crate) fn come_back_with(
        &self,
        url: &str,
        issuer: Option<&str>,
        returned: Returned,
    ) -> Result<(), SignInError> {
        let services = self.services();
        let (slot, pending) = services.returned(&state_of(url), BROWSER).unwrap();
        let finish = services.finish(&slot, pending, issuer, returned);
        self.core.rt.block_on(finish)
    }

    pub(crate) fn sign_in(&self) {
        self.come_back(&self.connect().unwrap()).unwrap();
    }
}
