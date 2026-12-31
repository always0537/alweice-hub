use std::sync::Arc;

use hub_base::bus::Bus;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_base::testing::START;
use hub_base::{AuthState, BaseHooks, CoreConfig, PartEnv};
use tokio::sync::watch;

use super::MachinesState;
use crate::Deps;
use crate::hooks::Hooks;
use crate::machines::tests::Harness;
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
    MachinesState {
        push: h.push.clone(),
        machines,
        self_update,
        ..part.state
    }
}
