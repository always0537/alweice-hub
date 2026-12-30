#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::live::{self, add_agent, ev, request, wait_until, write_script};
use common::machines::{
    CONNECT_WITHIN, browser as as_browser, connect_to, eventually, rig, with_token,
};
use common::push::{
    Got, PushService, kind_and_session, listed_title, new_ids, page_done_session, page_session,
    topic, turned_on,
};
use common::quota::{
    IDLE, browser, cli, close, first_session, idle_lines, quota, quota_core, quota_lines, until,
    wait_lines, write_email, write_quotas,
};
use common::{TestCore, files_under, sign_in};
use hub_core::machines::MachineState;
use hub_core::push_testing::TestBrowser;
use serde_json::{Value, json};

fn relayed(a: &TestCore, b: &TestCore) {
    let before = b.relays();
    connect_to(a, "m1", b);
    wait_until("the relay on the remote", || b.relays() == before + 1);
}

fn ask(hub: &TestCore, id: &str, what: &str, body: &str, status: u16) {
    let path = format!("/api/machines/m1/api/sessions/{id}/{what}");
    let r = with_token(hub, "POST", &path, Some(body));
    assert_eq!(r.status, status, "{}", r.body);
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

#[test]
fn only_the_hub_that_started_a_session_pushes_its_notices() {
    let (a, b, d) = (live::core(), live::core(), live::core());
    let [at_a, at_b, at_d] = [(); 3].map(|()| PushService::start());
    let (_, a_browser) = turned_on(&a, &at_a, "a");
    let (b_cookie, b_browser) = turned_on(&b, &at_b, "b");
    let (_, d_browser) = turned_on(&d, &at_d, "d");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);
    relayed(&d, &b);

    let x = session_from(&a, &b, &agent, json!([request("r1")]));
    assert_eq!(session_of(&at_a.next(), &a_browser), x);
    let y = page_session(&b, &b_cookie, &agent, json!([request("r1")]));
    assert_eq!(session_of(&at_b.next(), &b_browser), y);
    let z = done_session_from(&d, &b, &agent);
    assert_eq!(session_of(&at_d.next(), &d_browser), z);

    let separator = done_session_from(&a, &b, &agent);
    assert_eq!(session_of(&at_a.next(), &a_browser), separator);
}

#[test]
fn the_hub_that_took_a_session_over_pushes_its_notices() {
    let (a, b, d) = (live::core(), live::core(), live::core());
    let [at_a, at_b, at_d] = [(); 3].map(|()| PushService::start());
    let (_, a_browser) = turned_on(&a, &at_a, "a");
    let (b_cookie, b_browser) = turned_on(&b, &at_b, "b");
    let (_, d_browser) = turned_on(&d, &at_d, "d");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);
    relayed(&d, &b);

    let error = ev("turn_ended", json!({"reason": "error", "message": "boom"}));
    let x = session_from(&a, &b, &agent, json!([error]));
    assert_eq!(session_of(&at_a.next(), &a_browser), x);

    ask(&d, &x, "take-over", "{}", 200);
    ask(&d, &x, "prompts", r#"{"text":"again"}"#, 202);
    assert_eq!(
        kind_and_session(&at_d.next(), &d_browser),
        ("failed".to_string(), x)
    );
    let separator = done_session_from(&a, &b, &agent);
    assert_eq!(session_of(&at_a.next(), &a_browser), separator);
    let separator = page_done_session(&b, &b_cookie, &agent);
    assert_eq!(session_of(&at_b.next(), &b_browser), separator);
}

#[test]
fn the_remote_does_not_push_for_a_hub_that_is_gone() {
    let a = live::core();
    let b = live::core();
    let cookie = sign_in(&a);
    let there = PushService::start();
    let (b_cookie, b_browser) = turned_on(&b, &there, "b");
    let agent = add_agent(&b, None, "Work");
    let mut events = cli(&b);
    relayed(&a, &b);

    let x = session_from(&a, &b, &agent, json!([live::delay(5_000), request("r1")]));
    let r = as_browser(&a, &cookie, "DELETE", "/api/machines/m1", None);
    assert_eq!(r.status, 204, "{}", r.body);
    wait_until("the relay to end", || b.relays() == 0);
    let state = live::list(&b).into_iter().find(|s| s["id"] == x).unwrap()["state"].clone();
    assert_eq!(state, "running", "the request came before the relay ended");

    let notice = until(&mut events, |e| e["type"] == "session.notice")
        .pop()
        .unwrap();
    assert_eq!(notice["session"], x);
    let separator = page_done_session(&b, &b_cookie, &agent);
    assert_eq!(session_of(&there.next(), &b_browser), separator);
}

#[test]
fn a_session_that_ends_by_failing_is_pushed_here() {
    let a = live::core();
    let b = live::core();
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);

    let exited = ev("exited", json!({"reason": "exit code 1: boom"}));
    let x = session_from(&a, &b, &agent, json!([exited]));
    assert_eq!(
        kind_and_session(&here.next(), &a_browser),
        ("failed".to_string(), x)
    );
}

#[test]
fn what_the_remote_does_not_notify_is_not_pushed() {
    let a = live::core();
    let b = live::core();
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    let mut events = cli(&b);
    relayed(&a, &b);

    let waiting = session_from(&a, &b, &agent, json!([request("r1"), request("r2")]));
    assert_eq!(session_of(&here.next(), &a_browser), waiting);
    until(&mut events, |e| {
        e["type"] == "session.request"
            && e["data"]["requestId"]
                .as_str()
                .is_some_and(|r| r.ends_with("r2"))
    });

    let long = session_from(&a, &b, &agent, json!([live::delay(1_000_000)]));
    until(&mut events, |e| {
        e["type"] == "session.turn_started" && e["session"] == long
    });
    ask(&a, &long, "interrupt", "{}", 202);
    let ended = until(&mut events, |e| {
        e["type"] == "session.turn_ended" && e["session"] == long
    });
    assert_eq!(ended.last().unwrap()["data"]["reason"], "interrupted");

    let separator = done_session_from(&a, &b, &agent);
    assert_eq!(session_of(&here.next(), &a_browser), separator);
}

#[test]
fn a_renamed_machine_is_pushed_with_its_new_name() {
    let a = live::core();
    let b = live::core();
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);

    a.machines().rename(&"m1".to_string(), "gpu");
    let done = done_session_from(&a, &b, &agent);
    let got = here.next();
    let title = as_notice_title(listed_title(&b, &done));
    assert_remote_push(&got, &a_browser, ("m1", "gpu"), ("done", &done, title));
}

#[test]
fn a_restarted_hub_does_not_push_the_remotes_old_notices_again() {
    let mut a = live::core();
    let b = live::core();
    let here = PushService::start();
    let (_, a_browser) = turned_on(&a, &here, "a");
    let agent = add_agent(&b, None, "Work");
    relayed(&a, &b);
    let old = done_session_from(&a, &b, &agent);
    assert_eq!(session_of(&here.next(), &a_browser), old);

    a.restart();
    wait_until("the old relay to end", || b.relays() == 0);
    wait_until("m1 to be offline", || {
        a.machines()
            .get(&"m1".to_string())
            .is_some_and(|m| m.state == MachineState::Offline)
    });
    relayed(&a, &b);
    let new = done_session_from(&a, &b, &agent);
    assert_eq!(session_of(&here.next(), &a_browser), new);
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
fn a_browser_here_has_the_remote_read_its_quotas() {
    let a = live::core();
    let b = quota_core(|c| c.quota_idle = Some(IDLE));
    let agent = add_agent(&b, None, "work");
    write_quotas(&b, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&b, &agent);
    relayed(&a, &b);
    assert!(quota_lines(&b).is_empty(), "{:?}", quota_lines(&b));

    let looking = browser(&a);
    assert_eq!(
        wait_lines(&b, 1),
        [format!("quota {agent} claude connect ok")]
    );

    close(looking);
    wait_until("no browser on the remote", || b.browsers() == 0);
    std::thread::sleep(IDLE);
    let before = idle_lines(&b);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(idle_lines(&b), before, "{:?}", quota_lines(&b));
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

const E2E: &str = "/home/keyuser/e2e";

fn put(r: &common::machines::Rig, path: &str, content: &str) {
    let b64 = STANDARD.encode(content);
    r.sh(&format!("echo {b64} | base64 -d > {path}"));
}

#[test]
fn a_remote_that_restarts_pushes_its_new_notices_only() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.sh(&format!(
        "mkdir -p {E2E}/home/.claude {E2E}/bin {E2E}/work && echo '{{}}' > \
         {E2E}/home/.claude/.credentials.json && echo '{{}}' > {E2E}/quota-script.json"
    ));
    put(
        &r,
        &format!("{E2E}/bin/claude"),
        "#!/bin/sh\necho '9.9.9 (Claude Code)'\n",
    );
    r.sh(&format!("chmod +x {E2E}/bin/claude"));
    let mut script = new_ids(json!([live::turn_done()]));
    script["log"] = json!(format!("{E2E}/script.log"));
    put(&r, &format!("{E2E}/script.json"), &script.to_string());
    // The ssh sessions get these; `docker exec` does not.
    let data = "/home/keyuser/.alweice-hub";
    r.sshd.set_session_env(&[
        ("HUB_DATA_DIR", data),
        ("HUB_TEST_SESSION_SCRIPT", &format!("{E2E}/script.json")),
        ("HUB_TEST_HOME", &format!("{E2E}/home")),
        ("HUB_TEST_PATH", &format!("{E2E}/bin")),
        ("HUB_TEST_QUOTA_SCRIPT", &format!("{E2E}/quota-script.json")),
    ]);
    r.sh("~/.alweice-hub/bin/alweice-hub stop");

    r.c.set_password(live::PASSWORD);
    r.add_container("box");
    r.c.restart();
    r.wait_state("box", MachineState::Connected, CONNECT_WITHIN);
    let here = PushService::start();
    let (_, a_browser) = turned_on(&r.c, &here, "a");
    let body = json!({"kind": "claude", "dir": null, "name": "work"}).to_string();
    let added = with_token(&r.c, "POST", "/api/machines/box/api/agents", Some(&body));
    assert_eq!(added.status, 201, "{}", added.body);
    let agent = added.json()["id"].as_str().unwrap().to_string();
    let start = |text: &str| start_on(&r.c, "box", &agent, &format!("{E2E}/work"), text);
    let remote_title = |id: &str| {
        let list = with_token(&r.c, "GET", "/api/machines/box/api/sessions", None).json();
        let listed = list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed: {list}"))["title"]
            .clone();
        as_notice_title(listed)
    };

    let first = start("Fix login bug");
    let got = here.next();
    assert_remote_push(
        &got,
        &a_browser,
        ("box", &name_of(&r.c, "box")),
        ("done", &first, remote_title(&first)),
    );

    let old_run = r.c.relay().runs()["box"].clone();
    r.sh("set -a; . /etc/environment; set +a; ~/.alweice-hub/bin/alweice-hub restart");
    eventually(CONNECT_WITHIN, "the relay of the restarted remote", || {
        r.c.relay()
            .runs()
            .get("box")
            .is_some_and(|run| *run != old_run)
    });
    let second = start("Fix the logout bug");
    let got = here.next();
    assert_remote_push(
        &got,
        &a_browser,
        ("box", &name_of(&r.c, "box")),
        ("done", &second, remote_title(&second)),
    );
}
