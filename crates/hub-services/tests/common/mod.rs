#![allow(dead_code, unused_imports)]

pub use hub_base::testing::*;
pub use hub_services::testing::{
    Call, FakeService, Held, Part, Reply, Seen, Step, first_account, requests, state_of, tool,
};
pub use hub_services::{
    AccountStatus, Hooks, McpResult, Service, ServiceError, ServiceState, Services,
};

use hub_services::ServicesState;
use serde_json::{Value, json};

pub type TestCore = PartCore<ServicesState, Hooks>;

pub fn start(hooks: Hooks) -> (TestCore, String) {
    let core = hub_services::testing::start(hooks);
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    (core, cookie)
}

pub fn with(services: &[Service]) -> Hooks {
    Hooks {
        services: Some(services.to_vec()),
        ..Hooks::default()
    }
}

pub fn start_with_jira() -> (TestCore, String, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(with(&[fake.service()]));
    (core, cookie, fake)
}

pub fn path(c: &Client, cookie: &str, rest: &str) -> String {
    let account = first_account(c, cookie, "jira");
    format!("/api/services/accounts/{account}/{rest}")
}

pub fn connect(c: &Client, cookie: &str) -> Resp {
    let path = path(c, cookie, "connect");
    browser(c, cookie, "POST", &path, Some("{}"))
}

pub fn page(c: &Client, cookie: &str) -> String {
    let r = connect(c, cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["url"].as_str().unwrap().to_string()
}

pub fn count(c: &TestCore, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    c.db().query_row(&sql, [], |r| r.get(0)).unwrap()
}

pub fn come_back(c: &Client, cookie: &str, fake: &FakeService, url: &str) -> Resp {
    finish(c, cookie, url, json!({ "code": fake.authorize(url) }))
}

pub fn finish(c: &Client, cookie: &str, url: &str, mut fields: Value) -> Resp {
    fields["state"] = json!(state_of(url));
    let body = fields.to_string();
    browser(c, cookie, "POST", "/api/services/callback", Some(&body))
}

pub fn disconnect(c: &Client, cookie: &str) -> Resp {
    let path = path(c, cookie, "sign-in");
    browser(c, cookie, "DELETE", &path, None)
}

pub fn unlock(c: &Client, cookie: &str) {
    let body = json!({ "password": PASSWORD }).to_string();
    let r = browser(c, cookie, "POST", "/api/unlock", Some(&body));
    assert_eq!(r.status, 204, "{}", r.body);
}

pub fn kept_refresh_token(c: &TestCore) -> Option<String> {
    let sql = "SELECT refresh_token FROM service_sign_ins WHERE account_id = ?1";
    c.db()
        .query_row(sql, [account(c)], |r| r.get(0))
        .ok()
        .flatten()
}

pub fn core_log(c: &TestCore) -> String {
    std::fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap_or_default()
}

pub fn account(c: &TestCore) -> String {
    c.state().services.first_account("jira").unwrap()
}

pub fn call(c: &TestCore, tool: &str, args: Value) -> Result<McpResult, ServiceError> {
    c.rt.block_on(c.state().services.call(&account(c), tool, args))
}

pub fn read_tools(c: &TestCore) -> Result<Vec<Value>, ServiceError> {
    c.rt.block_on(c.state().services.read_tools(&account(c)))
}

pub fn status(c: &TestCore) -> AccountStatus {
    c.state().services.status().remove(0)
}

pub fn wait_until_listed(c: &TestCore) {
    wait_until("the tools and the account", || {
        let now = status(c);
        now.listed_at.is_some() && now.signed_in_as.is_some()
    });
}

pub fn tools(c: &TestCore) -> Option<Vec<String>> {
    let catalog = c.state().services.catalog();
    let name = |tool: &Value| tool["name"].as_str().unwrap().to_string();
    let jira = catalog.first()?;
    assert_eq!((jira.id.as_str(), jira.name.as_str()), ("jira", "Jira"));
    Some(jira.tools.iter().map(name).collect())
}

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

pub fn services(core: &TestCore, cookie: &str) -> Value {
    let r = browser(core, cookie, "GET", SERVICES, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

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
