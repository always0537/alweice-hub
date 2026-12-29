//! A core with the services part only, served in-process on a free port, and the helpers of
//! `hub_base::testing`.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub use hub_base::testing::*;
pub use hub_services::testing::{FakeService, Held, Part, Reply, Seen, Step};
pub use hub_services::{Hooks, Service, Services};

use hub_base::paths::PathRules;
use hub_services::{Deps, ServicesState};

pub type TestCore = PartCore<ServicesState, Hooks>;

/// With a password, and the cookie of a browser that is signed in.
pub fn start(hooks: Hooks) -> (TestCore, String) {
    let core = PartCore::start(
        PathRules::new(hub_services::rules()),
        hub_services::testing::migrations(),
        hooks,
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move { hub_services::assemble(&env, Deps::for_test(), hooks).await })
        },
    );
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    (core, cookie)
}

/// Only these services are there.
pub fn with(services: &[Service]) -> Hooks {
    Hooks {
        services: Some(services.to_vec()),
        ..Hooks::default()
    }
}

/// [`start`] with one fake service, `jira`.
pub fn start_with_jira() -> (TestCore, String, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(with(&[fake.service()]));
    (core, cookie, fake)
}

pub fn connect(c: &Client, cookie: &str) -> Resp {
    browser(c, cookie, "POST", "/api/services/jira/connect", Some("{}"))
}

/// The sign-in page `connect` gives.
pub fn page(c: &Client, cookie: &str) -> String {
    let r = connect(c, cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["url"].as_str().unwrap().to_string()
}

/// The value of `name` in the query of `url`, still encoded.
pub fn query<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let pairs = url.split_once('?')?.1.split('&');
    let mut pairs = pairs.filter_map(|pair| pair.split_once('='));
    pairs.find(|(n, _)| *n == name).map(|(_, value)| value)
}

/// How many rows `table` has.
pub fn count(c: &TestCore, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    c.db().query_row(&sql, [], |r| r.get(0)).unwrap()
}
