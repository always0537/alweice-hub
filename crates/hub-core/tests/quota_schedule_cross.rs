#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::live::*;
use common::quota::*;
use common::{Socket, TestCore, next, origin, sign_in, try_connect};
use hub_core::clock::Clock;
use hub_core::server::ReadStarts;
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite;

fn claude_folder(c: &TestCore, folder: &str) {
    let dir = c.home().join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
}

fn agy_token(c: &TestCore) -> PathBuf {
    c.home()
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token")
}

fn add_agy(c: &TestCore) -> String {
    write_fake_cli(&c.bin(), "agy", "1.0").unwrap();
    let token = agy_token(c);
    fs::create_dir_all(token.parent().unwrap()).unwrap();
    fs::write(&token, "token").unwrap();
    let body = json!({ "kind": "agy", "dir": null, "name": "agy" }).to_string();
    let r = send(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn prompt(c: &TestCore, session: &Value, text: &str) {
    let path = format!("/api/sessions/{}/prompts", session["id"].as_str().unwrap());
    let r = send(c, "POST", &path, Some(&json!({ "text": text }).to_string()));
    assert_eq!(r.status, 202, "{}", r.body);
}

fn remove_cli(c: &TestCore, name: &str) {
    for file in fs::read_dir(c.bin()).unwrap() {
        let path = file.unwrap().path();
        if path.file_stem().is_some_and(|stem| stem == name) {
            fs::remove_file(path).unwrap();
        }
    }
}

fn turns_ended(socket: &mut Socket, n: usize) {
    for _ in 0..n {
        until(socket, |e| e["type"] == "session.turn_ended");
    }
}

#[test]
fn a_browser_connecting_reads_quota() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);

    std::thread::sleep(QUIET);
    assert_eq!(entry(&c, &agent).unwrap()["quota"], Value::Null);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));

    let mut socket = browser(&c);
    let sent = until(&mut socket, |e| e["type"] == "agent.quota")
        .pop()
        .unwrap();
    assert_eq!(
        sent["data"],
        json!({"agentId": agent, "quota": quota(1500), "updatedAt": c.clock.now(),
               "error": null})
    );
    assert_eq!(
        wait_lines(&c, 1),
        [format!("quota {agent} claude connect ok")]
    );

    close(socket);
    let _socket = browser(&c);
    assert_eq!(
        wait_lines(&c, 2),
        [
            format!("quota {agent} claude connect ok"),
            format!("quota {agent} claude connect ok"),
        ]
    );
}

#[test]
fn a_locked_browser_is_not_connected() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    let cookie = sign_in(&c);
    let origin = origin(&c);
    let headers = [("Cookie", cookie.as_str()), ("Origin", origin.as_str())];
    let connect = || {
        let mut socket = try_connect(&c, "since=0", &headers).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(next(&mut socket)["type"], "hello");
        socket
    };
    let mut socket = connect();
    let connected = vec![format!("quota {agent} claude connect ok")];
    assert_eq!(wait_lines(&c, 1), connected);

    let r = c.req(
        "POST",
        "/api/lock",
        &[("Cookie", &cookie), common::JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    loop {
        if let tungstenite::Message::Close(frame) = common::read_message(&mut socket).unwrap() {
            assert_eq!(
                frame.map(|f| u16::from(f.code)),
                Some(hub_core::events::LOCKED)
            );
            break;
        }
    }
    while socket.read().is_ok() {}
    std::thread::sleep(QUIET);
    assert_eq!(quota_lines(&c), connected);

    let body = json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/unlock",
        &[("Cookie", &cookie), common::JSON],
        Some(&body),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    let _socket = connect();
    assert_eq!(
        wait_lines(&c, 2),
        [
            format!("quota {agent} claude connect ok"),
            format!("quota {agent} claude connect ok"),
        ]
    );
}

#[test]
fn cli_sockets_are_not_browsers() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);

    let _socket = cli(&c);
    std::thread::sleep(QUIET);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
    assert_eq!(entry(&c, &agent).unwrap()["quota"], Value::Null);
}

#[test]
fn starting_reads_when_browsers_are_there() {
    let mut c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    let socket = browser(&c);
    wait_lines(&c, 1);

    c.restart();
    drop(socket);
    let _socket = browser(&c);
    assert_eq!(
        wait_lines(&c, 2),
        [
            format!("quota {agent} claude connect ok"),
            format!("quota {agent} claude connect ok"),
        ]
    );
    wait_until("the new core's entry", || {
        entry(&c, &agent).is_some_and(|e| e["quota"] == quota(1500))
    });
}

#[test]
fn a_new_agent_is_read_at_once() {
    let c = quota_core(|c| claude_folder(c, ".claude-two"));
    let a = add_agent(&c, None, "work");
    let b = add_agent(&c, Some("~/.claude-two"), "two");
    write_quotas(
        &c,
        json!({ &a: {"quota": quota(1500)}, &b: {"quota": quota(2500)} }),
    );

    let socket = browser(&c);
    create(&c, &a, "hi");
    assert_eq!(wait_lines(&c, 1), [format!("quota {a} claude new ok")]);

    close(socket);
    first_session(&c, &b);
    std::thread::sleep(QUIET);
    assert_eq!(quota_lines(&c).len(), 1, "{:?}", quota_lines(&c));
    let _socket = browser(&c);
    let mut lines = wait_lines(&c, 3);
    lines.sort();
    let mut expected = vec![
        format!("quota {a} claude connect ok"),
        format!("quota {a} claude new ok"),
        format!("quota {b} claude connect ok"),
    ];
    expected.sort();
    assert_eq!(lines, expected);
}

#[test]
fn agy_turns_read_quota() {
    let c = quota_core(|_| {});
    let claude = add_agent(&c, None, "work");
    let agy = add_agy(&c);
    write_quotas(
        &c,
        json!({ &claude: {"quota": quota(1500)}, &agy: {"quota": quota(2500)} }),
    );
    let mut socket = cli(&c);

    create(&c, &claude, "hi");
    until(&mut socket, |e| e["type"] == "session.turn_ended");
    create(&c, &agy, "hi");
    assert_eq!(wait_lines(&c, 1), [format!("quota {agy} agy turn ok")]);
    std::thread::sleep(QUIET);
    assert_eq!(quota_lines(&c).len(), 1, "{:?}", quota_lines(&c));
    assert_eq!(entry(&c, &agy).unwrap()["quota"], quota(2500));
    assert_eq!(entry(&c, &claude).unwrap()["quota"], Value::Null);
}

#[test]
fn quota_script_entries() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    first_session(&c, &agent);
    let no_entry = json!({"kind": "unavailable", "message": "no quota script entry"});

    let mut lines = 0;
    let mut read = |script: Option<&str>| {
        match script {
            Some(text) => fs::write(quota_script_path(&c), text).unwrap(),
            None => {
                let _ = fs::remove_file(quota_script_path(&c));
            }
        }
        let socket = browser(&c);
        lines += 1;
        wait_lines(&c, lines);
        close(socket);
        entry(&c, &agent).unwrap()
    };

    let unavailable =
        json!({ &agent: {"error": {"kind": "unavailable", "message": "rate limited"}} });
    let got = read(Some(&unavailable.to_string()));
    assert_eq!(
        got["error"],
        json!({"kind": "unavailable", "message": "rate limited"})
    );
    let stale = json!({ &agent: {"error": {"kind": "stale"}} });
    assert_eq!(
        read(Some(&stale.to_string()))["error"],
        json!({"kind": "stale"})
    );
    let signed_out = json!({ &agent: {"error": {"kind": "not_signed_in"}} });
    assert_eq!(
        read(Some(&signed_out.to_string()))["error"],
        json!({"kind": "not_signed_in", "hint": "Sign in from Agent settings."})
    );
    let ok = json!({ &agent: {"quota": quota(1500)} });
    let got = read(Some(&ok.to_string()));
    assert_eq!(got["quota"], quota(1500));
    assert_eq!(got["error"], Value::Null);
    assert_eq!(read(None)["error"], no_entry);
    assert_eq!(read(Some("not json"))["error"], no_entry);
    assert_eq!(
        read(Some(
            &json!({"someone-else": {"quota": quota(1)}}).to_string()
        ))["error"],
        no_entry
    );
    assert_eq!(
        read(Some(&json!({ &agent: {"what": 1} }).to_string()))["error"],
        no_entry
    );
}

#[test]
fn a_gone_agents_read_is_not_taken() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(
        &c,
        json!({ &agent: {"quota": quota(1500), "delayMs": 1500}}),
    );
    let _socket = browser(&c);

    let first = create(&c, &agent, "hi");
    wait_until("the agent to be tracked", || entry(&c, &agent).is_some());
    let path = format!("/api/sessions/{}", first["id"].as_str().unwrap());
    assert_eq!(send(&c, "DELETE", &path, None).status, 204);
    wait_until("the agent to go", || entry(&c, &agent).is_none());

    write_quotas(&c, json!({ &agent: {"quota": quota(2500), "delayMs": 200}}));
    write_script(
        &c,
        live(
            json!({"agentSessionId": "8f1c2a4e-0000-4000-8000-000000000001"}),
            on_prompt(json!([turn_done()])),
        ),
    );
    create(&c, &agent, "hi");
    assert_eq!(wait_lines(&c, 1), [format!("quota {agent} claude new ok")]);

    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(quota_lines(&c).len(), 1, "{:?}", quota_lines(&c));
    assert_eq!(entry(&c, &agent).unwrap()["quota"], quota(2500));
}

#[test]
fn status_comes_first() {
    let c = quota_core(|c| claude_folder(c, ".claude-two"));
    let agent = add_agent(&c, Some("~/.claude-two"), "work");
    let folder = c.home().join(".claude-two");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    let mut lines = 0;
    let mut connect = || {
        let socket = browser(&c);
        lines += 1;
        let got = wait_lines(&c, lines);
        close(socket);
        (got.last().unwrap().clone(), entry(&c, &agent).unwrap())
    };

    let credentials = folder.join(".credentials.json");
    fs::remove_file(&credentials).unwrap();
    let (line, got) = connect();
    assert_eq!(line, format!("quota {agent} claude connect not_signed_in"));
    assert_eq!(
        got["error"],
        json!({"kind": "not_signed_in", "hint": "Sign in from Agent settings."})
    );
    assert_eq!(got["quota"], Value::Null);

    fs::write(&credentials, "").unwrap();
    let moved = c.home().join(".claude-moved");
    fs::rename(&folder, &moved).unwrap();
    let message = format!(
        "{} no longer exists. Restore it, or remove this agent.",
        folder.display()
    );
    let (line, got) = connect();
    assert_eq!(
        line,
        format!("quota {agent} claude connect unavailable: {message}")
    );
    assert_eq!(
        got["error"],
        json!({"kind": "unavailable", "message": message})
    );
    assert_eq!(got["quota"], Value::Null);

    fs::rename(&moved, &folder).unwrap();
    remove_cli(&c, "claude");
    let (line, got) = connect();
    assert_eq!(line, format!("quota {agent} claude connect ok"));
    assert_eq!(got["quota"], quota(1500));
    assert_eq!(got["error"], Value::Null);

    let agy = add_agy(&c);
    write_quotas(&c, json!({ &agy: {"quota": quota(2500)} }));
    let mut socket = cli(&c);
    let session = create(&c, &agy, "hi");
    turns_ended(&mut socket, 1);
    assert_eq!(
        wait_lines(&c, lines + 1).last().unwrap(),
        &format!("quota {agy} agy turn ok")
    );
    remove_cli(&c, "agy");
    prompt(&c, &session, "again");
    let message = "agy not found on PATH. Install it, then refresh.";
    assert_eq!(
        wait_lines(&c, lines + 2).last().unwrap(),
        &format!("quota {agy} agy turn unavailable: {message}")
    );
    let got = entry(&c, &agy).unwrap();
    assert_eq!(
        got["error"],
        json!({"kind": "unavailable", "message": message})
    );
    assert_eq!(got["quota"], quota(2500));
}

#[test]
fn agy_sign_in_hold() {
    let c = quota_core(|_| {});
    let agy = add_agy(&c);
    write_quotas(&c, json!({ &agy: {"error": {"kind": "not_signed_in"}} }));
    let mut socket = cli(&c);

    let session = create(&c, &agy, "hi");
    assert_eq!(
        wait_lines(&c, 1),
        [format!("quota {agy} agy turn not_signed_in")]
    );
    assert_eq!(
        entry(&c, &agy).unwrap()["error"],
        json!({"kind": "not_signed_in", "hint": "Sign in from Agent settings."})
    );
    turns_ended(&mut socket, 1);

    prompt(&c, &session, "two");
    turns_ended(&mut socket, 1);
    prompt(&c, &session, "three");
    turns_ended(&mut socket, 1);
    std::thread::sleep(QUIET);
    assert_eq!(quota_lines(&c).len(), 1, "{:?}", quota_lines(&c));

    std::thread::sleep(Duration::from_millis(1100));
    fs::write(agy_token(&c), "another token").unwrap();
    prompt(&c, &session, "four");
    assert_eq!(
        wait_lines(&c, 2),
        [
            format!("quota {agy} agy turn not_signed_in"),
            format!("quota {agy} agy turn not_signed_in"),
        ]
    );
}

#[test]
fn turns_while_reading_read_once_more() {
    let c = quota_core(|_| {});
    let agy = add_agy(&c);
    write_quotas(&c, json!({ &agy: {"quota": quota(2500), "delayMs": 800} }));
    let mut socket = cli(&c);

    let session = create(&c, &agy, "one");
    prompt(&c, &session, "two");
    prompt(&c, &session, "three");
    turns_ended(&mut socket, 3);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
    assert_eq!(
        wait_lines(&c, 2),
        [
            format!("quota {agy} agy turn ok"),
            format!("quota {agy} agy turn ok"),
        ]
    );
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(quota_lines(&c).len(), 2, "{:?}", quota_lines(&c));
}

fn idle_core(answer: impl FnOnce(&str) -> Value, script: Value) -> (TestCore, String) {
    idle_core_with(answer, script, |_| {})
}

fn idle_core_with(
    answer: impl FnOnce(&str) -> Value,
    script: Value,
    configure: impl FnOnce(&mut TestCore),
) -> (TestCore, String) {
    let c = quota_core(|c| {
        write_script(c, script);
        c.quota_idle = Some(IDLE);
        configure(c);
    });
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: answer(&agent) }));
    first_session(&c, &agent);
    (c, agent)
}

fn every_turn_ends() -> Value {
    live(json!({}), on_prompt(json!([turn_done()])))
}

const FIRST_READS: Duration = Duration::from_millis(1000);

fn idle_starts(starts: &ReadStarts, agent: &str) -> Vec<Instant> {
    starts
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.agent_id == agent && s.trigger == "idle")
        .map(|s| s.at)
        .collect()
}

#[test]
fn idle_agents_are_read_every_interval() {
    let starts = ReadStarts::default();
    let answer =
        |delay: Duration| json!({"quota": quota(1500), "delayMs": delay.as_millis() as u64});
    let (c, agent) = idle_core_with(
        |_| answer(FIRST_READS),
        every_turn_ends(),
        |c| c.quota_starts = Some(starts.clone()),
    );
    let socket = browser(&c);
    assert_eq!(
        wait_lines(&c, 1),
        [format!("quota {agent} claude connect ok")]
    );
    let next = c.dir.path().join("quotas.json.next");
    fs::write(&next, json!({ &agent: answer(Duration::ZERO) }).to_string()).unwrap();
    fs::rename(&next, quota_script_path(&c)).unwrap();

    let start = Instant::now();
    std::thread::sleep(Duration::from_secs(2));
    let end = Instant::now();
    let seen: Vec<Instant> = idle_starts(&starts, &agent)
        .into_iter()
        .filter(|at| (start..end).contains(at))
        .collect();
    let count = seen.len();
    assert!(count >= 2, "only {count} idle reads");
    assert!(count <= 7, "{count} idle reads");
    for pair in seen.windows(2) {
        let apart = pair[1] - pair[0];
        assert!(apart >= Duration::from_millis(250), "{apart:?} apart");
    }
    close(socket);
    let (mut lines, mut reads) = (0, 0);
    wait_until("the last idle read to end", || {
        lines = idle_lines(&c);
        reads = idle_starts(&starts, &agent).len();
        lines >= reads
    });
    let new = lines + 1 - reads;
    assert_eq!(
        new,
        1,
        "{:?} {:?}",
        idle_starts(&starts, &agent),
        quota_lines(&c)
    );
    assert!(
        quota_lines(&c)
            .iter()
            .skip(1)
            .all(|l| *l == format!("quota {agent} claude idle ok")),
        "{:?}",
        quota_lines(&c)
    );
}

#[test]
fn running_turns_pause_idle_reads() {
    let script = live(
        json!({}),
        json!({"prompts": [
            {"match": "slow", "steps": [delay(2000), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    );
    let (c, _) = idle_core(|_| json!({"quota": quota(1500)}), script);
    let mut socket = browser(&c);
    wait_lines(&c, 1);
    let session = list(&c)[0].clone();

    prompt(&c, &session, "slow");
    until(&mut socket, |e| {
        e["type"] == "session.state" && e["data"]["turnRunning"] == true
    });
    std::thread::sleep(Duration::from_millis(100));
    let before = idle_lines(&c);
    std::thread::sleep(Duration::from_millis(1400));
    assert_eq!(idle_lines(&c), before, "{:?}", quota_lines(&c));

    until(&mut socket, |e| e["type"] == "session.turn_ended");
    let ended = Instant::now();
    wait_until("an idle read", || idle_lines(&c) > before);
    assert!(
        ended.elapsed() < Duration::from_secs(1),
        "{:?}",
        ended.elapsed()
    );
}

#[test]
fn idle_reads_need_a_browser() {
    let (c, _) = idle_core(|_| json!({"quota": quota(1500)}), every_turn_ends());
    let socket = browser(&c);
    wait_lines(&c, 1);
    close(socket);
    let before = quota_lines(&c).len();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(quota_lines(&c).len(), before, "{:?}", quota_lines(&c));
}

#[test]
fn retry_after_pauses_idle_reads() {
    let error =
        json!({"error": {"kind": "unavailable", "message": "rate limited", "retryAfter": 2}});
    let (c, agent) = idle_core(|_| error, every_turn_ends());
    let _socket = browser(&c);
    assert_eq!(
        wait_lines(&c, 1),
        [format!(
            "quota {agent} claude connect unavailable: rate limited"
        )]
    );
    let read = Instant::now();

    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(idle_lines(&c), 0, "{:?}", quota_lines(&c));
    let until = read + Duration::from_millis(2500);
    std::thread::sleep(until.saturating_duration_since(Instant::now()));
    assert!(idle_lines(&c) >= 1, "{:?}", quota_lines(&c));
}

#[test]
fn shutdown_drops_scripted_reads() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(
        &c,
        json!({ &agent: {"quota": quota(1500), "delayMs": 3000} }),
    );
    first_session(&c, &agent);

    let _socket = browser(&c);
    let read = Instant::now();
    std::thread::sleep(Duration::from_millis(300));
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
    let stopping = Instant::now();
    c.shutdown_sessions();
    assert!(
        stopping.elapsed() < Duration::from_secs(4),
        "{:?}",
        stopping.elapsed()
    );

    let after = read + Duration::from_secs(5);
    std::thread::sleep(after.saturating_duration_since(Instant::now()));
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
}
