use std::sync::Arc;

use hub_base::bus::Bus;
use hub_base::clock::ManualClock;
use hub_base::testing::START;
use serde_json::Value;

use crate::PullsState;
use crate::hosts::GitHost;
use crate::pulls::Pulls;
use crate::testing::FakeCalls;

const TURNS: usize = 100_000;

pub(crate) struct Rig {
    pub(crate) pulls: Pulls,
    pub(crate) calls: FakeCalls,
    pub(crate) clock: Arc<ManualClock>,
    pub(crate) bus: Arc<Bus>,
}

pub(crate) async fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    for _ in 0..TURNS {
        if is_so() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("{what} did not come");
}

impl Rig {
    pub(crate) fn new(hosts: &[&'static dyn GitHost], calls: FakeCalls) -> Rig {
        let clock = Arc::new(ManualClock::new(START));
        let bus = Arc::new(Bus::new());
        let pulls = Pulls::start(Arc::new(calls.clone()), clock.clone(), &bus, hosts.to_vec());
        Rig {
            pulls,
            calls,
            clock,
            bus,
        }
    }

    pub(crate) fn state(&self) -> PullsState {
        PullsState {
            pulls: self.pulls.clone(),
        }
    }

    pub(crate) fn list(&self) -> Value {
        serde_json::to_value(self.pulls.view()).unwrap()
    }

    pub(crate) fn keys(&self) -> Vec<String> {
        keys(&self.list())
    }

    pub(crate) async fn updated(&self) -> Value {
        until("the end of the update", || self.list()["updating"] == false).await;
        self.list()
    }

    pub(crate) async fn update(&self) -> Value {
        self.pulls.refresh(0);
        self.updated().await
    }

    pub(crate) async fn asked(&self, times: usize) {
        until("the question", || self.calls.asked().len() == times).await;
    }
}

pub(crate) fn keys(list: &Value) -> Vec<String> {
    let pulls = list["pulls"].as_array().unwrap().iter();
    pulls
        .map(|pull| pull["key"].as_str().unwrap().to_string())
        .collect()
}
