#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::{self, add_agent, request, wait_until, write_script};
use common::machines::{connect_to, with_token};
use common::push::{Got, PushService, listed_title, new_ids, topic, turned_on};
use common::quota::write_email;
use common::{TestCore, files_under};
use hub_core::push_testing::TestBrowser;
use serde_json::{Value, json};

fn relayed(a: &TestCore, b: &TestCore) {
    let before = b.relays();
    connect_to(a, "m1", b);
    wait_until("the relay on the remote", || b.relays() == before + 1);
}

fn start_on(hub: &TestCore, machine: &str, agent: &str, cwd: &str, text: &str) -> String {
    let sessions = format!("/api/machines/{machine}/api/sessions");
    let body = live::create_body(agent, cwd, "");
    let r = with_token(hub, "POST", &sessions, Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    let id = r.json()["id"].as_str().unwrap().to_string();
    let body = json!({ "text": text }).to_string();
    let r = with_token(
        hub,
        "POST",
        &format!("{sessions}/{id}/prompts"),
        Some(&body),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    id
}

fn session_from(hub: &TestCore, b: &TestCore, agent: &str, steps: Value) -> String {
    write_script(b, new_ids(steps));
    start_on(hub, "m1", agent, &live::work_text(b), "Fix login bug")
}

fn done_session_from(hub: &TestCore, b: &TestCore, agent: &str) -> String {
    session_from(hub, b, agent, json!([live::turn_done()]))
}

fn name_of(a: &TestCore, id: &str) -> String {
    a.machines()
        .list()
        .into_iter()
        .find(|m| m.id == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
        .name
}

fn as_notice_title(title: Value) -> Value {
    if title.is_null() { json!("") } else { title }
}

fn assert_remote_push(
    got: &Got,
    browser: &TestBrowser,
    (machine, name): (&str, &str),
    (kind, id, title): (&str, &str, Value),
) {
    assert_eq!(
        got.payload(browser),
        json!({"v": 1, "kind": kind, "session": id, "title": title,
               "machine": {"id": machine, "name": name}})
    );
    let expected = topic(&format!("{machine}:{id}"));
    assert_eq!(got.header("Topic"), Some(expected.as_str()));
}

fn session_of(got: &Got, browser: &TestBrowser) -> Value {
    got.payload(browser)["session"].clone()
}

#[test]
fn a_remote_notice_is_pushed_here_with_the_machine() {
    let a = live::core();
    let b = live::core();
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);

    let waiting = session_from(&a, &b, &agent, json!([request("r1")]));
    let got = here.next();
    let title = as_notice_title(listed_title(&b, &waiting));
    assert_remote_push(
        &got,
        &a_browser,
        ("m1", &name_of(&a, "m1")),
        ("needs_you", &waiting, title),
    );
}

fn logged(c: &TestCore, text: &str) -> bool {
    std::fs::read_to_string(c.data_dir().join("logs").join("core.log"))
        .unwrap_or_default()
        .lines()
        .any(|l| l.ends_with(text))
}

#[test]
fn the_relay_answers_the_remotes_pings() {
    let a = live::core();
    let b = live::core_with(|c| {
        c.events_ping = Some(Duration::from_millis(100));
        c.relay_pong_timeout = Some(Duration::from_millis(500));
    });
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(b.relays(), 1);
    assert!(!logged(&b, hub_core::events::RELAY_PONG_TIMEOUT_LOG));
    let done = done_session_from(&a, &b, &agent);
    assert_eq!(session_of(&here.next(), &a_browser), done);
}

#[test]
fn the_remotes_email_is_neither_pushed_nor_logged_here() {
    const EMAIL: &str = "b@example.com";
    let a = live::core();
    let b = live::core();
    write_email(&b.home().join(".claude.json"), EMAIL);
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);

    let r = with_token(
        &a,
        "GET",
        &format!("/api/machines/m1/api/agents/{agent}/account"),
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "email": EMAIL }));
    let done = done_session_from(&a, &b, &agent);
    let got = here.next();
    assert_eq!(session_of(&got, &a_browser), done);
    let plain = a_browser.decrypt(&got.body).unwrap();
    assert!(!String::from_utf8_lossy(&plain).contains(EMAIL));
    for file in files_under(&a.data_dir().join("logs")) {
        let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        assert!(!text.contains(EMAIL), "{}", file.display());
    }
}
