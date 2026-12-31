#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use hub_base::testing::try_connect_at;
use hub_terminals::Hooks;
use serde_json::{Value, json};

const SIGNED_OUT: u16 = 4401;
const LOCKED: u16 = 4423;
const AWAY: u16 = 1001;

#[test]
fn a_terminal_is_seen_and_typed_in() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let mut viewer = c.watch(&terminal);
    viewer.size(120, 30);
    let colors = json!({ "type": "colors", "fg": "#f8f8f2", "bg": "#112233" });
    viewer.say(colors);
    let page = viewer.page();
    assert_eq!((page.cols, page.rows, page.mine), (120, 30, true));
    assert_eq!(shell.sizes().last(), Some(&(120, 30)));
    viewer.type_in("exit\r");
    wait_until("the input", || shell.written() == b"exit\r");
    let asked = b"\x1b]11;?\x07";
    shell.print(asked);
    assert_eq!(viewer.output(asked.len()), asked);
    let answered = b"exit\r\x1b]11;rgb:1111/2222/3333\x07";
    wait_until("the answer", || shell.written() == answered);
    wait_until("the time", || c.find(id(&terminal))["lastTypedAt"] == START);
    shell.print(b"bye");
    shell.exit();
    assert_eq!(viewer.output(3), b"bye");
    assert_eq!(viewer.said(), json!({ "type": "ended", "reason": "exit" }));
}

#[test]
fn another_hubs_terminal_can_only_be_watched() {
    let pty = FakePtyHost::default();
    let hooks = Hooks {
        first_size_wait: Some(Duration::from_secs(60 * 60)),
        ..patient()
    };
    let c = start_with(pty.clone(), Arc::new(pty), hooks);
    let r = from_a_hub(&c, "POST", TERMINALS, "", new(&c.work("work")));
    let terminal = r.json();
    let launch = r.header("x-alweice-launch").unwrap();
    let launch = launch.split_once(':').unwrap().1;
    let shell = c.shell(0);

    let mut here = c.watch(&terminal);
    let page = here.page();
    assert_eq!((page.cols, page.rows, page.mine), (80, 24, false));
    here.claim(100, 30);
    here.type_in("here");
    shell.print(b"output");
    assert_eq!(here.output(6), b"output");

    let bearer = c.bearer();
    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Via", "browser"),
        ("X-Alweice-Launch", launch),
    ];
    let mut there = Viewer::open(&c, &terminal, &headers);
    there.claim(90, 25);
    let page = there.page();
    assert_eq!((page.cols, page.rows, page.mine), (90, 25, true));
    there.type_in("there");
    wait_until("the input", || shell.written() == b"there");
    assert_eq!(shell.sizes(), [(80, 24), (90, 25)]);
    assert_eq!(here.page().cols, 90);
}

fn error_code(refused: (u16, String)) -> (u16, String) {
    let body: Value = serde_json::from_str(&refused.1).unwrap();
    let code = body["error"]["code"].as_str().unwrap().to_string();
    (refused.0, code)
}

#[test]
fn only_browsers_open_a_terminal() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let path = format!("{}/socket", path_of(&terminal));
    let refused = |headers: &[(&str, &str)]| {
        let refused = try_connect_at(&c, &path, headers).err().unwrap();
        error_code(refused)
    };
    assert_eq!(refused(&[]), (401, "UNAUTHORIZED".to_string()));
    let bearer = c.bearer();
    let with_token = refused(&[("Authorization", &bearer)]);
    assert_eq!(with_token, (403, "BROWSER_ONLY".to_string()));
    let from_elsewhere = refused(&[("Cookie", &c.cookie), ("Origin", "https://evil.example")]);
    assert_eq!(from_elsewhere, (403, "CROSS_SITE".to_string()));

    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Via", "browser"),
    ];
    assert!(try_connect_at(&c, &path, &headers).is_ok());
    let r = browser(&c, &c.cookie, "GET", &path, None);
    assert_error(&r, 400, "BAD_REQUEST", "Connect with a WebSocket.");
}

fn watch_and_get_stuck(c: &TestCore, terminal: &Value) -> [Viewer; 2] {
    let mut normal = c.watch(terminal);
    normal.size(250, 24);
    normal.page();
    normal.leave();
    let line = "0123456789".repeat(24);
    let lines: String = (0..5000).map(|n| format!("{n} {line}\r\n")).collect();
    c.shell(0).print(lines.as_bytes());
    c.shell(0).print(b"\x1b[6n");
    wait_until("the answer", || !c.shell(0).written().is_empty());
    let [mut normal, mut stuck] = [c.watch(terminal), c.watch(terminal)];
    normal.size(250, 24);
    let page = normal.page();
    assert!(page.drawing.len() > 1024 * 1024, "{}", page.drawing.len());
    stuck.size(250, 24);
    stuck.page_start();
    [normal, stuck]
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
        let [mut normal, mut stuck] = watch_and_get_stuck(&c, &terminal);
        let r = c.ask("POST", path, json!({}));
        assert_eq!(r.status, 204, "{}", r.body);
        assert_eq!(normal.closed(), (code, vec![]));
        c.shell(0).print(secret);
        let (stuck_code, output) = stuck.closed();
        assert_eq!(stuck_code, code);
        assert!(!is_in(&output));
        assert!(output.len() <= 128 * 1024, "{}", output.len());
        let line = format!("Closed a terminal's socket: {log}");
        wait_until("the log", || c.log().matches(&line).count() == 2);
    }

    let mut c = start();
    let terminal = c.create(&c.work("work"));
    let [mut normal, stuck] = watch_and_get_stuck(&c, &terminal);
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
    let mut viewer = c.watch(&terminal);
    viewer.size(80, 24);
    viewer.page();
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
