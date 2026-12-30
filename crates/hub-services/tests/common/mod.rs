//! A core with the services part only, served in-process on a free port, and the helpers of
//! `hub_base::testing`.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub use hub_base::testing::*;
pub use hub_services::testing::{Call, FakeService, Held, Part, Reply, Seen, Step, state_of, tool};
pub use hub_services::{
    Hooks, McpResult, Service, ServiceError, ServiceState, ServiceStatus, Services,
};

use hub_base::paths::PathRules;
use hub_services::{Deps, ServicesState};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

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

pub const APP: &str = "/api/services/jira/app";

pub fn start_with_own_app() -> (TestCore, String, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(with(&[Service {
        app_hint: Some("In the settings of your app.".to_string()),
        ..fake.service()
    }]));
    (core, cookie, fake)
}

pub fn put_client_id(c: &Client, cookie: &str, client_id: &str) -> Resp {
    let body = json!({ "clientId": client_id }).to_string();
    browser(c, cookie, "PUT", APP, Some(&body))
}

pub fn set_client_id(c: &Client, cookie: &str, client_id: &str) {
    let r = put_client_id(c, cookie, client_id);
    assert_eq!(r.status, 200, "{}", r.body);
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

/// Comes back from the sign-in page at `url` as the user who allowed it.
pub fn come_back(c: &Client, cookie: &str, fake: &FakeService, url: &str) -> Resp {
    finish(c, cookie, url, json!({ "code": fake.authorize(url) }))
}

/// Signs in to `jira` again or for the first time, without waiting for its list of tools.
pub fn sign_in_only(c: &Client, cookie: &str, fake: &FakeService) {
    let r = come_back(c, cookie, fake, &page(c, cookie));
    assert_eq!(r.status, 200, "{}", r.body);
}

/// `POST /api/services/callback` with these fields and the state of `url`.
pub fn finish(c: &Client, cookie: &str, url: &str, mut fields: Value) -> Resp {
    fields["state"] = json!(state_of(url));
    let body = fields.to_string();
    browser(c, cookie, "POST", "/api/services/callback", Some(&body))
}

pub fn disconnect(c: &Client, cookie: &str) -> Resp {
    browser(c, cookie, "DELETE", "/api/services/jira/sign-in", None)
}

/// Unlocks the browser, which stays the same one.
pub fn unlock(c: &Client, cookie: &str) {
    let body = json!({ "password": PASSWORD }).to_string();
    let r = browser(c, cookie, "POST", "/api/unlock", Some(&body));
    assert_eq!(r.status, 204, "{}", r.body);
}

/// The refresh token in the database; `None` without a sign-in.
pub fn kept_refresh_token(c: &TestCore) -> Option<String> {
    let sql = "SELECT refresh_token FROM service_sign_ins WHERE service = 'jira'";
    c.db().query_row(sql, [], |r| r.get(0)).ok().flatten()
}

/// What S2 keeps: one tool allowed for a session, and one turned off. Another service's stay.
pub fn add_settings(c: &TestCore) {
    c.db()
        .execute_batch(
            "INSERT INTO service_allowed VALUES ('local', 's1', 'jira', 'a'), ('local', 's1', 'x', 'a');
             INSERT INTO service_tools VALUES ('jira', 'b', 'off');",
        )
        .unwrap();
}

/// The services with something allowed for a session, and how many tools have a setting.
pub fn settings(c: &TestCore) -> (Vec<String>, i64) {
    let db = c.db();
    let mut sql = db.prepare("SELECT service FROM service_allowed").unwrap();
    let services = sql.query_map([], |r| r.get(0)).unwrap();
    let services = services.map(Result::unwrap).collect();
    (services, count(c, "service_tools"))
}

pub fn core_log(c: &TestCore) -> String {
    std::fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap_or_default()
}

pub fn call(c: &TestCore, tool: &str, args: Value) -> Result<McpResult, ServiceError> {
    c.rt.block_on(c.state().services.call("jira", tool, args))
}

pub fn read_tools(c: &TestCore) -> Result<Vec<Value>, ServiceError> {
    c.rt.block_on(c.state().services.read_tools("jira"))
}

/// How `jira` is now.
pub fn status(c: &TestCore) -> ServiceStatus {
    c.state().services.status().remove(0)
}

/// `call`, with an agent that can go away.
pub fn call_apart(c: &TestCore) -> JoinHandle<Result<McpResult, ServiceError>> {
    let services = c.state().services.clone();
    c.rt.spawn(async move { services.call("jira", "x", json!({})).await })
}

/// Waits until everything about `jira` was read with this sign-in.
pub fn wait_until_listed(c: &TestCore) {
    wait_until("the tools and the account", || {
        let now = status(c);
        now.listed_at.is_some() && now.account.is_some()
    });
}

/// The names of the tools the Hub has of `jira`; `None` when it is not there.
pub fn tools(c: &TestCore) -> Option<Vec<String>> {
    let catalog = c.state().services.catalog();
    let name = |tool: &Value| tool["name"].as_str().unwrap().to_string();
    let jira = catalog.first()?;
    assert_eq!((jira.id.as_str(), jira.name.as_str()), ("jira", "Jira"));
    Some(jira.tools.iter().map(name).collect())
}

/// The service ends the sign-in, which the Hub learns as it reads the list.
pub fn end_sign_in(core: &TestCore, fake: &FakeService) {
    fake.expire();
    let reply = Reply::OAuthError("invalid_grant".to_string(), "No".to_string());
    fake.answer_next(Step::Renew, reply);
    core.state().services.refresh();
    wait_until("the end of the sign-in", || {
        status(core).state == ServiceState::SignInAgain
    });
}

pub const SERVICES: &str = "/api/services";

/// What the page of the services reads.
pub fn services(core: &TestCore, cookie: &str) -> Value {
    let r = browser(core, cookie, "GET", SERVICES, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// How many times the browsers were told to read the services again: nothing else is on this bus.
pub fn events(core: &TestCore, cookie: &str) -> u64 {
    let mut socket = try_connect(core, "since=0", &[("Cookie", cookie)]).unwrap();
    let count = next(&mut socket)["data"]["seq"].as_u64().unwrap();
    for _ in 0..count {
        let event = next(&mut socket);
        assert_eq!(event["type"], "services.changed");
        assert_eq!(event["data"], json!({}));
    }
    count
}
