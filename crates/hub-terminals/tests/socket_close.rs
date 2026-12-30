#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use hub_base::clock::Clock;
use hub_terminals::Hooks;
use serde_json::{Value, json};

const REMOVED: u16 = 4404;
const CONNECT_AGAIN: u16 = 4410;
const SIGNED_OUT: u16 = 4401;
const LOCKED: u16 = 4423;
const AWAY: u16 = 1001;

fn watch(c: &TestCore, terminal: &Value) -> Viewer {
    let mut viewer = c.watch(terminal);
    viewer.size(80, 24);
    viewer.page();
    viewer
}

fn assert_all_closed(viewers: [Viewer; 2], code: u16) {
    for mut viewer in viewers {
        assert_eq!(viewer.closed().0, code);
    }
}

#[test]
fn a_new_owner_makes_everyone_connect_again() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let path = path_of(&terminal);
    let take_over = format!("{path}/take-over");
    let mut viewers = [watch(&c, &terminal), watch(&c, &terminal)];
    assert_eq!(c.ask("POST", &take_over, json!({})).status, 200);
    viewers[0].type_in("mine");
    wait_until("the input", || shell.written() == b"mine");

    let r = from_a_hub(&c, "POST", &take_over, "", json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_all_closed(viewers, CONNECT_AGAIN);
    let mut watching = watch(&c, &terminal);
    watching.type_in("not mine");
    shell.print(b"shown");
    assert_eq!(watching.output(5), b"shown");
    assert_eq!(shell.written(), b"mine");

    shell.exit();
    c.wait_for_end(id(&terminal));
    let late = c.watch(&terminal);
    assert_eq!(
        c.ask("POST", &format!("{path}/start"), json!({})).status,
        200
    );
    assert_all_closed([watching, late], CONNECT_AGAIN);
    let mut again = watch(&c, &terminal);
    again.type_in("again");
    wait_until("the input", || c.shell(1).written() == b"again");
}

#[test]
fn a_removed_terminal_says_so() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let viewers = [watch(&c, &terminal), watch(&c, &terminal)];
    let r = browser(&c, &c.cookie, "DELETE", &path_of(&terminal), None);
    assert_eq!(r.status, 204);
    assert_all_closed(viewers, REMOVED);
    let headers = [("Cookie", c.cookie.as_str())];
    for gone in [terminal, json!({ "id": "nope" })] {
        assert_eq!(Viewer::connect(&c, &gone, &headers).closed().0, REMOVED);
    }
}

const MORE_THAN_A_CONNECTION_TAKES: usize = 12 * 1024 * 1024;

fn print_few_cells_of_many_bytes(c: &TestCore) {
    let address = "0123456789".repeat(800);
    for n in 0..1600 {
        let link = format!("\x1b]8;;https://example.com/{n}/{address}\x1b\\{n}\r\n");
        c.shell(0).print(link.as_bytes());
    }
    c.shell(0).print(b"\x1b[6n");
    wait_until("the answer", || !c.shell(0).written().is_empty());
}

fn watch_and_get_stuck(c: &TestCore, terminal: &Value) -> ([Viewer; 2], usize) {
    print_few_cells_of_many_bytes(c);
    let mut normal = c.watch(terminal);
    normal.size(80, 24);
    let length = normal.page().drawing.len();
    assert!(length > MORE_THAN_A_CONNECTION_TAKES, "{length}");
    let mut stuck = c.watch(terminal);
    stuck.size(80, 24);
    assert_eq!(stuck.said()["type"], "screen");
    ([normal, stuck], length)
}

#[test]
fn a_locked_device_sees_nothing_more() {
    let secret = b"after the lock";
    let is_in = |output: &[u8]| output.windows(secret.len()).any(|part| part == secret);
    for (path, code, log) in [
        ("/api/lock", LOCKED, "its device is locked."),
        (
            "/api/auth/logout",
            SIGNED_OUT,
            "its sign-in is no longer valid.",
        ),
    ] {
        let c = start();
        let terminal = c.create(&c.work("work"));
        let ([mut normal, mut stuck], whole_screen) = watch_and_get_stuck(&c, &terminal);
        let r = c.ask("POST", path, json!({}));
        assert_eq!(r.status, 204, "{}", r.body);
        assert_eq!(normal.closed(), (code, vec![]));
        c.shell(0).print(secret);
        let (stuck_code, output) = stuck.closed();
        assert_eq!(stuck_code, code);
        assert!(!is_in(&output));
        assert!(output.len() < whole_screen, "{}", output.len());
        let line = format!("Closed a terminal's socket: {log}");
        wait_until("the log", || c.log().matches(&line).count() == 2);
    }

    let mut c = start();
    let terminal = c.create(&c.work("work"));
    let ([mut normal, stuck], _) = watch_and_get_stuck(&c, &terminal);
    let terminals = c.terminals();
    let answers = std::thread::spawn(move || normal.closed().0);
    c.stop();
    assert_eq!(answers.join().unwrap(), AWAY);
    assert_eq!(Arc::strong_count(&terminals), 1);
    drop(stuck);
}

#[test]
fn nothing_shown_or_typed_is_kept() {
    let mut c = start();
    let terminal = c.create(&c.work("work"));
    let mut viewer = watch(&c, &terminal);
    let (shown, typed) = ("shown-Zq81xK", "typed-Vw52pT");
    c.shell(0).print(shown.as_bytes());
    assert_eq!(viewer.output(shown.len()), shown.as_bytes());
    viewer.type_in(typed);
    wait_until("the input", || c.shell(0).written() == typed.as_bytes());
    wait_until("the time", || c.find(id(&terminal))["lastTypedAt"] == START);
    let told = json!(c.events()).to_string();
    c.rt.block_on(c.terminals().shutdown());
    c.stop();
    let files = files_under(&c.data_dir());
    assert!(files.iter().any(|file| file.ends_with("hub.db")));
    assert!(files.iter().any(|file| file.ends_with("core.log")));
    let mut kept: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    kept.push(told.into_bytes());
    for text in [shown, typed] {
        let is_in = |file: &Vec<u8>| file.windows(text.len()).any(|part| part == text.as_bytes());
        assert!(!kept.iter().any(is_in), "{text}");
    }
}

fn typed_at_kept(c: &TestCore) -> Option<i64> {
    let sql = "SELECT last_typed_at FROM terminals";
    c.db().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn times_told(c: &TestCore) -> Vec<i64> {
    let events = c.events().into_iter();
    let patches = events.filter(|event| event["type"] == "terminal.patch");
    patches
        .filter_map(|event| event["data"]["lastTypedAt"].as_i64())
        .collect()
}

fn type_at(c: &TestCore, terminal: &Value, viewer: &mut Viewer, time: i64) {
    c.clock.advance(time - c.clock.now());
    viewer.type_in("x");
    wait_until("the time", || c.find(id(terminal))["lastTypedAt"] == time);
}

#[test]
fn the_time_of_typing_is_told_and_kept_now_and_then() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let mut viewer = watch(&c, &terminal);
    for time in [START, START + 1, START + 2] {
        type_at(&c, &terminal, &mut viewer, time);
    }
    assert_eq!(times_told(&c), [START]);
    wait_until("the first time in the database", || {
        typed_at_kept(&c) == Some(START)
    });
    c.shell(0).refuse_to_end(true);
    c.rt.block_on(c.terminals().shutdown());
    assert_eq!(typed_at_kept(&c), Some(START + 2));

    let pty = FakePtyHost::default();
    let hooks = Hooks {
        typed_told_every: Some(Duration::ZERO),
        typed_kept_every: Some(Duration::ZERO),
        ..patient()
    };
    let c = start_with(pty.clone(), Arc::new(pty), hooks);
    let terminal = c.create(&c.work("work"));
    let mut viewer = watch(&c, &terminal);
    for time in [START, START + 1] {
        type_at(&c, &terminal, &mut viewer, time);
        wait_until("the time in the database", || {
            typed_at_kept(&c) == Some(time)
        });
    }
    assert_eq!(times_told(&c), [START, START + 1]);
}
