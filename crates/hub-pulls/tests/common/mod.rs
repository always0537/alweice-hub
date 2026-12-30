#![allow(dead_code, unused_imports)]

pub use hub_base::testing::*;
pub use hub_pulls::testing::{Asked, FakeCalls, Held, LIST, ONE, TWO, listed};
pub use hub_pulls::{CallError, Hooks};

use std::sync::Arc;

use hub_base::paths::PathRules;
use hub_pulls::hosts::GitHost;
use hub_pulls::{Deps, PullsState};
use serde_json::{Value, json};

pub const PULLS: &str = "/api/pulls";

pub struct Hub {
    pub core: PartCore<PullsState, Hooks>,
    pub cookie: String,
    pub calls: FakeCalls,
}

impl Hub {
    pub fn start(hosts: &[&'static dyn GitHost], calls: FakeCalls) -> Hub {
        let hooks = Hooks {
            hosts: Some(hosts.to_vec()),
        };
        let given = calls.clone();
        let core = PartCore::start(
            PathRules::new(hub_pulls::rules()),
            [hub_base::store::MIGRATIONS, hub_pulls::MIGRATIONS].concat(),
            hooks,
            move |env, hooks| {
                let env = env.clone();
                let calls = Arc::new(given.clone());
                Box::pin(async move { hub_pulls::assemble(&env, Deps { calls }, hooks).await })
            },
        );
        core.set_password(PASSWORD);
        let cookie = sign_in(&core);
        Hub {
            core,
            cookie,
            calls,
        }
    }

    pub fn list(&self) -> Value {
        let r = browser(&self.core, &self.cookie, "GET", PULLS, None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    pub fn refresh(&self, max_age: i64) {
        let body = json!({ "maxAge": max_age }).to_string();
        let r = self.post_refresh(&body);
        assert_eq!((r.status, r.body.as_str()), (202, "{}"));
    }

    pub fn post_refresh(&self, body: &str) -> Resp {
        let path = "/api/pulls/refresh";
        browser(&self.core, &self.cookie, "POST", path, Some(body))
    }

    pub fn wait_until_updated(&self) -> Value {
        wait_until("the update to end", || self.list()["updating"] == false);
        self.list()
    }

    pub fn update(&self) -> Value {
        self.refresh(0);
        self.wait_until_updated()
    }

    pub fn keys(&self) -> Vec<String> {
        keys(&self.list())
    }

    pub fn wait_until_asked(&self, times: usize) {
        wait_until("the questions", || self.calls.asked().len() == times);
    }

    pub fn unlock(&self) {
        let body = json!({ "password": PASSWORD }).to_string();
        let r = browser(&self.core, &self.cookie, "POST", "/api/unlock", Some(&body));
        assert_eq!(r.status, 204, "{}", r.body);
    }

    pub fn events(&self) -> u64 {
        let headers = [("Cookie", self.cookie.as_str())];
        let mut socket = try_connect(&self.core, "since=0", &headers).unwrap();
        let count = next(&mut socket)["data"]["seq"].as_u64().unwrap();
        for _ in 0..count {
            let event = next(&mut socket);
            assert_eq!(event["type"], "pulls.changed");
            assert_eq!(event["data"], json!({}));
        }
        count
    }
}

pub fn keys(list: &Value) -> Vec<String> {
    let pulls = list["pulls"].as_array().unwrap().iter();
    pulls
        .map(|pull| pull["key"].as_str().unwrap().to_string())
        .collect()
}
