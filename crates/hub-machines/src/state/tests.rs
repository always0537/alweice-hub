use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::response::Response;
use hub_base::auth::Auth;
use hub_base::bus::Bus;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_base::testing::START;
use hub_base::{AuthState, BaseHooks, CoreConfig, PartEnv};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::MachinesState;
use crate::Deps;
use crate::hooks::Hooks;
use crate::machines::tests::Harness;
use crate::messages::requests::REQUEST_WAIT;
use crate::messages::{MAIL_WAIT, Messages};
use crate::testing::FakeUpdater;
use crate::update_api;

fn env(h: &Harness) -> PartEnv {
    let data_dir = h.dir.path().to_path_buf();
    let clock = Arc::new(ManualClock::new(START));
    let config = CoreConfig {
        home: None,
        data_dir: data_dir.clone(),
        clock: clock.clone(),
        token: "a token".to_string(),
        proxy_origins: Vec::new(),
        askpass_exe: data_dir.join("askpass"),
        computer_name: "TEST-PC".to_string(),
        search_path: None,
    };
    let log = Log::new(&data_dir);
    let hooks = BaseHooks::default();
    let auth = AuthState::new(0, config.clone(), h.db.clone(), log.clone(), hooks.clone());
    let (never_closes, closing) = watch::channel(false);
    std::mem::forget(never_closes);
    PartEnv {
        config,
        db: h.db.clone(),
        clock,
        log,
        bus: Arc::new(Bus::new()),
        closing,
        stop_requested: Arc::new(watch::channel(None).0),
        auth,
        hooks,
    }
}

pub(crate) async fn state_with(h: &Harness, updater: Arc<FakeUpdater>) -> MachinesState {
    let env = env(h);
    let deps = Deps {
        updater: updater.clone(),
        ..Deps::for_test(&env)
    };
    let part = crate::assemble(&env, deps, Hooks::default()).await.unwrap();
    let machines = Arc::new(h.machines.clone());
    let updates = part.state.updates.clone();
    let self_update = update_api::self_update(updater, machines.clone(), updates, h.dir.path());
    let (log, relays) = (part.state.log.clone(), part.state.relays.clone());
    let services = part.state.services.clone();
    let messages = Messages::new(log, relays, services, MAIL_WAIT, REQUEST_WAIT);
    messages.set_machines(h.machines.clone());
    MachinesState {
        messages: Arc::new(messages),
        push: h.push.clone(),
        machines,
        self_update,
        ..part.state
    }
}

pub(crate) fn browser() -> Option<Extension<Auth>> {
    let id_hash = "a".to_string();
    Some(Extension(Auth::Cookie { id_hash }))
}

pub(crate) async fn answer_of(response: Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    let body = serde_json::from_slice(&body.unwrap()).unwrap_or(Value::Null);
    (status, body)
}

pub(crate) fn refused(status: u16, code: &str, message: &str) -> (u16, Value) {
    let body = json!({"error": {"code": code, "message": message}});
    (status, body)
}

pub(crate) fn token_required() -> (u16, Value) {
    let message = "This action is only available from the command line.";
    refused(403, "TOKEN_REQUIRED", message)
}

pub(crate) async fn comes_true(is_so: impl Fn() -> bool) -> bool {
    let waiting = async {
        while !is_so() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let within = Duration::from_secs(60);
    tokio::time::timeout(within, waiting).await.is_ok()
}
