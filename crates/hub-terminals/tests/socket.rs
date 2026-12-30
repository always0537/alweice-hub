#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use hub_base::testing::try_connect_at;
use hub_terminals::Hooks;
use serde_json::{Value, json};

fn error_code(refused: (u16, String)) -> (u16, String) {
    let body: Value = serde_json::from_str(&refused.1).unwrap();
    let code = body["error"]["code"].as_str().unwrap().to_string();
    (refused.0, code)
}

#[test]
fn the_first_viewer_gets_its_size() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let line = "0123456789".repeat(9);
    for n in 0..1000 {
        shell.print(format!("{n} {line}\r\n").as_bytes());
    }
    wait_until("the output", || c.shown(&terminal).contains("999 0123"));

    let mut viewer = c.watch(&terminal);
    viewer.size(120, 30);
    viewer.say(json!({ "type": "colors", "fg": "#f8f8f2", "bg": "#1b1c18" }));
    let page = viewer.page();
    assert_eq!((page.cols, page.rows, page.mine), (120, 30, true));
    assert!(page.drawing.len() > 64 * 1024, "{}", page.drawing.len());
    assert_eq!(shell.sizes().last(), Some(&(120, 30)));
    shell.print(b"after");
    assert_eq!(viewer.output(5), b"after");
}

#[test]
fn a_viewer_that_says_nothing_gets_the_screen() {
    let wait = Duration::from_millis(300);
    let pty = FakePtyHost::default();
    let hooks = Hooks {
        first_size_wait: Some(wait),
        ..Hooks::default()
    };
    let c = start_with(pty.clone(), Arc::new(pty), hooks);
    let terminal = c.create(&c.work("work"));
    let before = Instant::now();
    let mut viewer = c.watch(&terminal);
    let page = viewer.page();
    assert!(before.elapsed() >= wait);
    assert_eq!((page.cols, page.rows), (80, 24));
    assert_eq!(c.shell(0).sizes(), [(80, 24)]);
}

#[test]
fn a_later_viewer_sees_what_came_before() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let mut first = c.watch(&terminal);
    first.size(80, 24);
    let mut screen = first.page().screen();
    let mut length = 0;
    for n in 0..200 {
        let line = format!("\x1b[3{}mline {n}\r\n", n % 8);
        shell.print(line.as_bytes());
        length += line.len();
    }
    shell.print(b"the last line");
    screen.feed(&first.output(length + "the last line".len()));

    let mut second = c.watch(&terminal);
    second.size(80, 24);
    let page = second.page();
    let mut third = c.watch(&terminal);
    third.size(80, 24);
    assert_eq!(page.drawing, third.page().drawing);
    assert_eq!(page.screen().snapshot(), screen.snapshot());
    assert!(page.text().contains("line 0"));
    assert!(page.text().contains("the last line"));
}

#[test]
fn input_goes_to_the_shell_in_order() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let mut viewers = [c.watch(&terminal), c.watch(&terminal)];
    for viewer in &mut viewers {
        viewer.size(80, 24);
        viewer.page();
    }
    viewers[0].input("a", false);
    wait_until("the input", || shell.written() == b"a");
    assert_eq!(c.find(id(&terminal))["lastTypedAt"], json!(null));
    for data in ["b", "c", "d"] {
        viewers[0].type_in(data);
    }
    wait_until("the input", || shell.written() == b"abcd");
    wait_until("the time", || c.find(id(&terminal))["lastTypedAt"] == START);
    for (n, data) in ["e", "f", "g", "h"].into_iter().enumerate() {
        viewers[n % 2].type_in(data);
        wait_until("the input", || shell.written().ends_with(data.as_bytes()));
    }
    assert_eq!(shell.written(), b"abcdefgh");
    shell.print(b"echo");
    for viewer in &mut viewers {
        assert_eq!(viewer.output(4), b"echo");
    }
}

#[test]
fn what_is_not_understood_is_dropped() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let mut viewer = c.watch(&terminal);
    viewer.size(80, 24);
    viewer.page();
    viewer.type_in(&"x".repeat(16 * 1024 + 1));
    for text in [
        "not json",
        "[]",
        r#"{"type":"run","data":"x"}"#,
        r#"{"data":"x"}"#,
        r#"{"type":"input","beat":1,"typed":true}"#,
        r#"{"type":"input","data":"x","beat":1}"#,
        r#"{"type":"input","data":7,"beat":1,"typed":true}"#,
        r#"{"type":"size","cols":100}"#,
        r#"{"type":"size","cols":-1,"rows":30}"#,
    ] {
        viewer.say_text(text);
    }
    let longest = "y".repeat(16 * 1024);
    viewer.type_in(&longest);
    wait_until("the input", || !shell.written().is_empty());
    assert_eq!(shell.written(), longest.as_bytes());
    assert_eq!(shell.sizes(), [(80, 24)]);
    shell.print(b"still here");
    assert_eq!(viewer.output(10), b"still here");
}

#[test]
fn the_last_screen_stays_after_the_shell_ended() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let mut viewer = c.watch(&terminal);
    viewer.size(80, 24);
    viewer.page();
    let last = "bye ".repeat(25_000);
    shell.print(last.as_bytes());
    shell.exit();
    assert_eq!(viewer.output(last.len()), last.as_bytes());
    let ended = json!({ "type": "ended", "reason": "exit" });
    assert_eq!(viewer.said(), ended);

    c.wait_for_end(id(&terminal));
    let mut later = c.watch(&terminal);
    assert!(later.page().text().contains("bye"));
    assert_eq!(later.said(), ended);
    for viewer in [&mut viewer, &mut later] {
        viewer.type_in("x");
        viewer.size(100, 40);
    }
    assert_eq!(c.find(id(&terminal))["lastTypedAt"], json!(null));
    assert_eq!((shell.written(), shell.sizes()), (vec![], vec![(80, 24)]));
}

#[test]
fn after_a_restart_there_is_no_screen() {
    let mut c = start();
    let terminal = c.create(&c.work("work"));
    c.shell(0).print(b"before");
    c.rt.block_on(c.terminals().shutdown());
    c.restart();
    let ended = json!({ "type": "ended", "reason": "hub-stopped" });
    assert_eq!(c.watch(&terminal).said(), ended);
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
