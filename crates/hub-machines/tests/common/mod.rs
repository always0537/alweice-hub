//! A core with the machines part only, served in-process on a free port, and the helpers of
//! `hub_base::testing`. There are no sessions, files or agents, so a machine that is another core
//! of these has none either.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub mod live;
pub mod machines;
pub mod quota;

pub use hub_base::testing::*;
pub use hub_machines::testing::{push, remote};

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use hub_base::Part;
use hub_base::bus::Bus;
use hub_base::paths::PathRules;
use hub_machines::machines::Machines;
use hub_machines::machines::relay::Relay;
use hub_machines::testing::FakeUpdater;
use hub_machines::{Deps, Hooks, MachinesState};
use serde_json::Value;

pub struct TestCore {
    core: PartCore<MachinesState, Hooks>,
    /// `Deps::updater`; the same one serves again on `restart()`.
    pub updater: Arc<FakeUpdater>,
}

/// No password is set.
pub fn start() -> TestCore {
    let updater: Arc<FakeUpdater> = Arc::default();
    let given = updater.clone();
    let core = PartCore::start_with_own_events(
        PathRules::new(hub_machines::rules()),
        hub_machines::testing::migrations(),
        Hooks::default(),
        move |env, hooks| {
            let env = env.clone();
            let deps = Deps {
                updater: given.clone(),
                ..Deps::for_test(&env)
            };
            Box::pin(async move {
                let part = hub_machines::assemble(&env, deps, hooks).await?;
                part.state.connect();
                part.state.follow();
                let state = part.state.clone();
                Ok(Part {
                    router: part.router,
                    state: part.state,
                    // The whole core ends the links before the part's own stop.
                    stop: Box::new(move || {
                        Box::pin(async move {
                            state.shutdown_links().await;
                            (part.stop)().await;
                        })
                    }),
                })
            })
        },
    );
    TestCore { core, updater }
}

impl TestCore {
    pub fn relay(&self) -> Relay {
        self.state().relay()
    }

    /// The remote machines of the running core.
    pub fn machines(&self) -> Arc<Machines> {
        self.state().machines.clone()
    }

    /// The bus of the running core, to publish events on.
    pub fn bus(&self) -> Arc<Bus> {
        self.state().bus.clone()
    }

    /// How many event sockets another Hub relays this core through now (`relay=1`).
    pub fn relays(&self) -> usize {
        self.state().relays()
    }

    /// How many browsers count for the quota service now.
    pub fn browsers(&self) -> usize {
        self.state().browsers()
    }

    /// `DataLinks::request_for_test`.
    pub fn data_request(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let links = &self.state().datalinks;
        self.rt
            .block_on(links.request_for_test(id, method, path, body))
    }

    /// `DataLinks::stream_for_test`.
    pub fn data_stream(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let links = &self.state().datalinks;
        self.rt
            .block_on(links.stream_for_test(id, method, path, body))
    }
}

impl Deref for TestCore {
    type Target = PartCore<MachinesState, Hooks>;

    fn deref(&self) -> &PartCore<MachinesState, Hooks> {
        &self.core
    }
}

impl DerefMut for TestCore {
    fn deref_mut(&mut self) -> &mut PartCore<MachinesState, Hooks> {
        &mut self.core
    }
}
