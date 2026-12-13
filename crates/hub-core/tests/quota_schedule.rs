//! When the quota service reads an agent's quota (DESIGN-17 C3): a browser connecting, the
//! start, an agent's first session, a turn of a kind whose turns bring no quota. Nothing here
//! reads a real quota: every read goes through the quota script (`TestCore::quota_script`).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::live::*;
use common::{Socket, TestCore, next, origin, sign_in, try_connect};
use hub_core::clock::Clock;
use hub_core::server::ReadStarts;
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite;

/// How long a test waits to see that something does not happen.
const QUIET: Duration = Duration::from_secs(1);

fn quota_script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("quotas.json")
}

/// Writes the quota script.
fn write_quotas(c: &TestCore, script: Value) {
    fs::write(quota_script_path(c), script.to_string()).unwrap();
}

/// [`core_with`] reading quotas from the quota script (empty at first), idle reads an hour
/// apart, and every prompt ending its turn at once.
fn quota_core(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    core_with(|c| {
        write_script(c, live(json!({}), on_prompt(json!([turn_done()]))));
        write_quotas(c, json!({}));
        c.quota_script = Some(quota_script_path(c));
        c.quota_idle = Some(Duration::from_secs(3600));
        configure(c);
    })
}

/// A quota with one 5h window used `used_bp`.
fn quota(used_bp: u64) -> Value {
    json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
        {"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}
    ]}]})
}

/// Connects to the event socket as a browser (with a new sign-in); its `hello` read.
fn browser(c: &TestCore) -> Socket {
    let cookie = sign_in(c);
    let origin = origin(c);
    let mut socket = try_connect(c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Connects to the event socket with the CLI's token; its `hello` read.
fn cli(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Closes the socket and waits a little for the core to count it gone.
fn close(mut socket: Socket) {
    let _ = socket.close(None);
    while socket.read().is_ok() {}
    std::thread::sleep(Duration::from_millis(300));
}

/// The messages up to and including the first for which `pick` holds.
fn until(socket: &mut Socket, pick: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(socket);
        let done = pick(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// The `quota …` lines of the core's log, without their time and level.
fn quota_lines(c: &TestCore) -> Vec<String> {
    fs::read_to_string(c.data_dir().join("logs").join("core.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(" INFO quota ").map(|(_, rest)| rest))
        .map(|rest| format!("quota {rest}"))
        .collect()
}

/// Waits until the log has `n` `quota` lines; they.
fn wait_lines(c: &TestCore, n: usize) -> Vec<String> {
    wait_until(&format!("{n} quota lines"), || quota_lines(c).len() >= n);
    quota_lines(c)
}

/// The entry of `agent_id` in `GET /api/quotas`, if any.
fn entry(c: &TestCore, agent_id: &str) -> Option<Value> {
    let r = get(c, "/api/quotas");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["quotas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["agentId"] == agent_id)
        .cloned()
}

/// Starts a session of `agent_id` and waits until the quota service tracks the agent.
fn first_session(c: &TestCore, agent_id: &str) -> Value {
    let session = create(c, agent_id, "hi");
    wait_until("the agent to be tracked", || entry(c, agent_id).is_some());
    session
}

/// Makes `~/<folder>` a signed-in Claude Code folder.
fn claude_folder(c: &TestCore, folder: &str) {
    let dir = c.home().join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
}

/// The Antigravity sign-in file.
fn agy_token(c: &TestCore) -> PathBuf {
    c.home()
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token")
}

/// A signed-in Antigravity agent (a fake `agy` and its sign-in file). Returns its id.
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

/// Removes the fake CLI `name` from the core's PATH.
fn remove_cli(c: &TestCore, name: &str) {
    for file in fs::read_dir(c.bin()).unwrap() {
        let path = file.unwrap().path();
        if path.file_stem().is_some_and(|stem| stem == name) {
            fs::remove_file(path).unwrap();
        }
    }
}

/// Reads on until `n` `session.turn_ended` have come.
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

    // No browser: nothing is read.
    std::thread::sleep(QUIET);
    assert_eq!(entry(&c, &agent).unwrap()["quota"], Value::Null);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));

    // A browser connects: read once.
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

    // Each time again: a reload, a reconnect.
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

    // Locked: the socket closes, and the browser counts as gone.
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
    // Answers the close, so the core lets go of the socket at once.
    while socket.read().is_ok() {}
    std::thread::sleep(QUIET);
    assert_eq!(quota_lines(&c), connected);

    // Unlocked, it connects again: one more read.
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

    // The core starts again: the browser comes back once it is up, so it is a connect.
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

    // A browser is there: the first session's agent is read at once.
    let socket = browser(&c);
    create(&c, &a, "hi");
    assert_eq!(wait_lines(&c, 1), [format!("quota {a} claude new ok")]);

    // No browser: not read until one connects.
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

    // A Claude Code turn ends: its turns bring their quota, nothing is read.
    create(&c, &claude, "hi");
    until(&mut socket, |e| e["type"] == "session.turn_ended");
    // An Antigravity turn ends: read, with no browser.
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

    // Each read is a browser connecting; the script is read again each time.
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
        json!({"kind": "not_signed_in", "hint": "Run claude in a terminal to sign in"})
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

    // The first session: a read starts. The session goes while it runs.
    let first = create(&c, &agent, "hi");
    wait_until("the agent to be tracked", || entry(&c, &agent).is_some());
    let path = format!("/api/sessions/{}", first["id"].as_str().unwrap());
    assert_eq!(send(&c, "DELETE", &path, None).status, 204);
    wait_until("the agent to go", || entry(&c, &agent).is_none());

    // A new first session: another read, done before the first.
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

    // The first read ends too, for an entry that is gone: dropped, not logged.
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(quota_lines(&c).len(), 1, "{:?}", quota_lines(&c));
    assert_eq!(entry(&c, &agent).unwrap()["quota"], quota(2500));
}

#[test]
fn status_comes_first() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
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

    // Not signed in: the script is not used.
    let credentials = c.home().join(".claude").join(".credentials.json");
    fs::remove_file(&credentials).unwrap();
    let (line, got) = connect();
    assert_eq!(line, format!("quota {agent} claude connect not_signed_in"));
    assert_eq!(
        got["error"],
        json!({"kind": "not_signed_in", "hint": "Run claude in a terminal to sign in"})
    );
    assert_eq!(got["quota"], Value::Null);

    // The folder is gone.
    fs::write(&credentials, "").unwrap();
    let folder = c.home().join(".claude");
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

    // No CLI: reading Claude Code's quota does not need it.
    fs::rename(&moved, &folder).unwrap();
    remove_cli(&c, "claude");
    let (line, got) = connect();
    assert_eq!(line, format!("quota {agent} claude connect ok"));
    assert_eq!(got["quota"], quota(1500));
    assert_eq!(got["error"], Value::Null);

    // Reading Antigravity's does: the script is not used.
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

    // Reading says it is not signed in.
    let session = create(&c, &agy, "hi");
    assert_eq!(
        wait_lines(&c, 1),
        [format!("quota {agy} agy turn not_signed_in")]
    );
    assert_eq!(
        entry(&c, &agy).unwrap()["error"],
        json!({"kind": "not_signed_in", "hint": "Run agy in a terminal to sign in"})
    );
    turns_ended(&mut socket, 1);

    // Not read again (nor logged) while the sign-in file stays the same.
    prompt(&c, &session, "two");
    turns_ended(&mut socket, 1);
    prompt(&c, &session, "three");
    turns_ended(&mut socket, 1);
    std::thread::sleep(QUIET);
    assert_eq!(quota_lines(&c).len(), 1, "{:?}", quota_lines(&c));

    // Signed in again: the file changed, read again.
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

    // Three turns end within the first read.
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

/// The idle interval of the tests of idle reads.
const IDLE: Duration = Duration::from_millis(300);

/// The number of `idle` lines in the log.
fn idle_lines(c: &TestCore) -> usize {
    quota_lines(c)
        .iter()
        .filter(|l| l.split(' ').nth(3) == Some("idle"))
        .count()
}

/// A core reading idle agents every [`IDLE`], with an agent whose quota the script gives
/// (`answer`) and a session of it; the agent's id.
fn idle_core(answer: impl FnOnce(&str) -> Value, script: Value) -> (TestCore, String) {
    idle_core_with(answer, script, |_| {})
}

/// [`idle_core`], with `configure` run on the core before it starts.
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

/// How long the reads take until the test has seen the `connect` line: the first idle read
/// then ends well after that line, however late the test looks at the log.
const FIRST_READS: Duration = Duration::from_millis(1000);

/// When each idle read of `agent` the core noted started, in order.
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
    // From now on every read is answered at once. Written in one step (a read never finds
    // the script half written).
    let next = c.dir.path().join("quotas.json.next");
    fs::write(&next, json!({ &agent: answer(Duration::ZERO) }).to_string()).unwrap();
    fs::rename(&next, quota_script_path(&c)).unwrap();

    // Watch for 2 seconds: the idle reads that start meanwhile, as the core noted their
    // starts (it keeps them `IDLE` apart; their lines come when each read ends).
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
    // Each read noted has one line, and each line a read noted. The reads of an agent run one
    // at a time and no idle read starts once no browser looks: once the last one is over,
    // every read but the last has its line, and `new` is what the last one added. (The lines
    // are counted before the reads, so a read starting in between cannot add a line.)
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

    // A turn runs: no idle read.
    prompt(&c, &session, "slow");
    until(&mut socket, |e| {
        e["type"] == "session.state" && e["data"]["turnRunning"] == true
    });
    // A read that started just before is let finish.
    std::thread::sleep(Duration::from_millis(100));
    let before = idle_lines(&c);
    std::thread::sleep(Duration::from_millis(1400));
    assert_eq!(idle_lines(&c), before, "{:?}", quota_lines(&c));

    // It ends: idle reads again within a second.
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

    // The read starts as the browser connects.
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

    // The read is gone: never logged.
    let after = read + Duration::from_secs(5);
    std::thread::sleep(after.saturating_duration_since(Instant::now()));
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
}
