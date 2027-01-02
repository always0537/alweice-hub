use std::sync::{Arc, mpsc};

use hub_base::testing::{PartCore, part_env, wait_until};
use hub_base::{BaseHooks, Db};
use serde_json::{Value, json};
use tokio::task::{JoinHandle, spawn_blocking, yield_now};

use super::{FakeService, Held, Reply, Step, start, state_of};
use crate::app::{EnteredApp, OwnApp};
use crate::errors::{ServiceError, SignInError};
use crate::mcp::McpResult;
use crate::secret::Secret;
use crate::service::Service;
use crate::services::{Services, Slot, lock};
use crate::settings::NotSet;
use crate::sign_in::Returned;
use crate::status::{AccountStatus, ServiceState};
use crate::store;
use crate::{Hooks, ServicesState};

pub(crate) const CLIENT_SECRET: &str = "fake+secret/1&2=3";

pub(crate) const BROWSER: &str = "browser";

pub(crate) const ORIGIN: &str = "http://localhost";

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
        OneService::start_with(Hooks::default(), Vec::new(), service)
    }

    pub(crate) fn start_with(
        hooks: Hooks,
        others: Vec<Service>,
        service: impl FnOnce(&FakeService) -> Service,
    ) -> OneService {
        let fake = FakeService::start();
        let services = [vec![service(&fake)], others].concat();
        let core = start(Hooks {
            services: Some(services),
            ..hooks
        });
        OneService { core, fake }
    }

    pub(crate) fn jira() -> OneService {
        OneService::start(FakeService::service)
    }

    pub(crate) fn signed_in() -> OneService {
        OneService::signed_in_with(Hooks::default())
    }

    pub(crate) fn signed_in_with(hooks: Hooks) -> OneService {
        let one = OneService::start_with(hooks, Vec::new(), FakeService::service);
        one.sign_in_and_list();
        one
    }

    pub(crate) fn with_own_app() -> OneService {
        OneService::start(|fake| own_app(fake.service()))
    }

    pub(crate) fn with_app_secret() -> OneService {
        OneService::start(|fake| app_with_secret(fake.service()))
    }

    pub(crate) fn services(&self) -> Services {
        self.core.state().services.clone()
    }

    pub(crate) fn slot(&self) -> Arc<Slot> {
        self.services().slots().remove(0)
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
        self.connect_from(ORIGIN)
    }

    pub(crate) fn connect_from(&self, origin: &str) -> Result<String, SignInError> {
        self.connect_to(&self.slot(), origin)
    }

    pub(crate) fn connect_to(&self, slot: &Arc<Slot>, origin: &str) -> Result<String, SignInError> {
        let services = self.services();
        let connect = services.connect(slot, origin, BROWSER.to_string());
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

    pub(crate) fn sign_in_and_list(&self) {
        self.sign_in();
        self.wait_until_listed(&self.slot());
    }

    pub(crate) fn add_account(&mut self, service: &str, name: &str) -> Arc<Slot> {
        let account = store::add_account(&self.core.db(), service, name, "", false).unwrap();
        self.core.restart();
        self.services().slot(&account.id).unwrap()
    }

    pub(crate) fn sign_in_to(&self, id: &str, fake: &FakeService) {
        self.sign_in_slot(&self.services().first_slot(id).unwrap(), fake);
    }

    pub(crate) fn sign_in_slot(&self, slot: &Arc<Slot>, fake: &FakeService) {
        let url = self.connect_to(slot, ORIGIN).unwrap();
        let code = Returned::Code(Secret(fake.authorize(&url)));
        self.come_back_with(&url, None, code).unwrap();
        self.wait_until_listed(slot);
    }

    fn wait_until_listed(&self, slot: &Slot) {
        wait_until("the tools and the account", || {
            let sign_in = slot.sign_in().unwrap();
            sign_in.listed_at.is_some() && sign_in.signed_in_as.is_some()
        });
        wait_until_the_change_is_told(&self.services());
    }

    pub(crate) fn sign_out(&self) {
        let (services, slot) = (self.services(), self.slot());
        self.core.rt.block_on(services.sign_out(&slot)).unwrap();
    }

    pub(crate) fn end_sign_in(&self) {
        end_sign_in(&self.core, &self.fake);
    }

    pub(crate) fn call(&self) -> Result<McpResult, ServiceError> {
        self.call_with("x", json!({}))
    }

    pub(crate) fn call_with(&self, tool: &str, args: Value) -> Result<McpResult, ServiceError> {
        let services = self.services();
        self.core
            .rt
            .block_on(services.call(&self.slot().id, tool, args))
    }

    pub(crate) fn call_apart(&self) -> JoinHandle<Result<McpResult, ServiceError>> {
        let services = self.services();
        let account = self.slot().id.clone();
        let call = async move { services.call(&account, "x", json!({})).await };
        self.core.rt.spawn(call)
    }

    pub(crate) fn read_tools(&self) -> Result<Vec<Value>, ServiceError> {
        let services = self.services();
        self.core.rt.block_on(services.read_tools(&self.slot().id))
    }

    pub(crate) fn status(&self) -> AccountStatus {
        self.services().status().remove(0)
    }

    pub(crate) fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        let db = self.core.db();
        db.query_row(&sql, [], |row| row.get(0)).unwrap()
    }

    pub(crate) fn kept_refresh_token(&self) -> Option<String> {
        let sql = "SELECT refresh_token FROM service_sign_ins WHERE account_id = ?1";
        let read = self
            .core
            .db()
            .query_row(sql, [&self.slot().id], |row| row.get(0));
        read.ok().flatten()
    }

    /// Tokio lets a paused time jump ahead whenever only timers are left, but not while something
    /// runs in `spawn_blocking`.
    pub(crate) fn in_paused_time<T>(
        &self,
        hooks: Hooks,
        run: impl AsyncFnOnce(Services) -> T,
    ) -> T {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().start_paused(true).build().unwrap();
        let hooks = Hooks {
            services: Some(vec![self.fake.service()]),
            ..hooks
        };
        runtime.block_on(async {
            let (_holds_time, over) = mpsc::channel::<()>();
            spawn_blocking(move || over.recv());
            let db = Db::new(self.core.db());
            let (env, _) = part_env(&self.core.data_dir(), None, db, BaseHooks::default());
            run(Services::start(&env, &hooks).await.unwrap()).await
        })
    }

    pub(crate) fn told(&self) -> u64 {
        self.services().0.bus.upgrade().unwrap().seq()
    }

    pub(crate) fn log(&self) -> String {
        let file = self.core.data_dir().join("logs/core.log");
        std::fs::read_to_string(file).unwrap_or_default()
    }
}

pub(crate) fn end_sign_in(core: &PartCore<ServicesState, Hooks>, fake: &FakeService) {
    let services = &core.state().services;
    fake.expire();
    fake.answer_next(Step::Renew, invalid_grant());
    services.refresh();
    wait_until("the end of the sign-in", || {
        services.status()[0].state == ServiceState::SignInAgain
    });
    wait_until_the_change_is_told(services);
}

pub(crate) fn end_now(slot: &Slot) {
    let sign_in = &mut lock(&slot.known).sign_in;
    sign_in.as_mut().unwrap().access_token = None;
}

fn wait_until_the_change_is_told(services: &Services) {
    services.0.db.call_blocking(|_| Ok(())).unwrap();
}

pub(crate) fn invalid_grant() -> Reply {
    Reply::OAuthError("invalid_grant".to_string(), "No".to_string())
}

pub(crate) async fn reached(held: Held) -> Held {
    let wait = move || {
        held.reached();
        held
    };
    spawn_blocking(wait).await.unwrap()
}

pub(crate) async fn is_over<T>(task: &JoinHandle<T>) -> bool {
    for _ in 0..100 {
        yield_now().await;
    }
    task.is_finished()
}

pub(crate) fn query<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let pairs = url.split_once('?')?.1.split('&');
    let mut pairs = pairs.filter_map(|pair| pair.split_once('='));
    pairs.find(|(n, _)| *n == name).map(|(_, value)| value)
}
