#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use hub_terminals::Hooks;
use serde_json::{Value, json};

fn two_viewers(c: &TestCore, terminal: &Value) -> [Viewer; 2] {
    let mut first = c.watch(terminal);
    first.size(100, 30);
    let page = first.page();
    assert_eq!((page.cols, page.rows, page.mine), (100, 30, true));
    let mut second = c.watch(terminal);
    second.size(60, 20);
    let page = second.page();
    assert_eq!((page.cols, page.rows, page.mine), (100, 30, false));
    [first, second]
}

#[test]
fn looking_does_not_change_the_size() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let [mut first, mut second] = two_viewers(&c, &terminal);
    second.size(61, 21);
    second.type_in("x");
    wait_until("the input", || c.shell(0).written() == b"x");
    assert_eq!(c.shell(0).sizes(), [(80, 24), (100, 30)]);
    first.size(101, 30);
    for (viewer, mine) in [(&mut first, true), (&mut second, false)] {
        let page = viewer.page();
        assert_eq!((page.cols, page.mine), (101, mine));
    }
}

#[test]
fn a_claim_takes_the_size() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let [mut first, mut second] = two_viewers(&c, &terminal);
    second.claim(60, 20);
    for (viewer, mine) in [(&mut first, false), (&mut second, true)] {
        let page = viewer.page();
        assert_eq!((page.cols, page.rows, page.mine), (60, 20, mine));
    }
    let sizes = [(80, 24), (100, 30), (60, 20)];
    assert_eq!(c.shell(0).sizes(), sizes);

    second.claim(60, 20);
    second.type_in("x");
    wait_until("the claim", || c.shell(0).written() == b"x");
    first.claim(60, 20);
    for (viewer, mine) in [(&mut first, true), (&mut second, false)] {
        assert_eq!(viewer.page().mine, mine);
    }
    assert_eq!(c.shell(0).sizes(), sizes);
    c.shell(0).print(b"next");
    assert_eq!(second.output(4), b"next");
}

#[test]
fn a_size_outlives_its_viewer() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let [first, mut second] = two_viewers(&c, &terminal);
    drop(first);
    second.size(62, 22);
    second.type_in("x");
    wait_until("the input", || c.shell(0).written() == b"x");
    let mut third = c.watch(&terminal);
    third.size(63, 23);
    let page = third.page();
    assert_eq!((page.cols, page.rows, page.mine), (100, 30, false));
    assert_eq!(c.shell(0).sizes(), [(80, 24), (100, 30)]);

    drop((second, third));
    wait_until("the size of a viewer that opens it alone", || {
        let mut alone = c.watch(&terminal);
        alone.size(64, 24);
        let page = alone.page();
        (page.cols, page.rows, page.mine) == (64, 24, true)
    });
    assert_eq!(c.shell(0).sizes(), [(80, 24), (100, 30), (64, 24)]);
}

#[test]
fn sizes_are_kept_in_range() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let mut viewer = c.watch(&terminal);
    for (cols, rows, kept) in [(1, 999, (2, 300)), (9999, 1, (500, 1))] {
        viewer.claim(cols, 0);
        viewer.claim(0, rows);
        viewer.claim(cols, rows);
        let page = viewer.page();
        assert_eq!((page.cols, page.rows), kept);
    }
    assert_eq!(c.shell(0).sizes(), [(80, 24), (2, 300), (500, 1)]);
}

#[test]
fn only_the_size_owner_tells_the_focus() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let [mut first, mut second] = two_viewers(&c, &terminal);
    for signal in ["\x1b[I", "\x1b[O"] {
        second.input(signal, false);
    }
    second.input("\x1b[<35;1;1M", false);
    let moved = b"\x1b[<35;1;1M".to_vec();
    wait_until("the mouse", || c.shell(0).written() == moved);
    for signal in ["\x1b[O", "\x1b[I"] {
        first.input(signal, false);
    }
    let all = [&*moved, b"\x1b[O\x1b[I"].concat();
    wait_until("the focus", || c.shell(0).written() == all);
}

#[test]
fn colors_are_the_size_owners() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let [mut first, mut second] = two_viewers(&c, &terminal);
    let shell = c.shell(0);
    let mut answered = 0;
    let mut answer = |viewer: &mut Viewer| {
        viewer.type_in("|");
        wait_until("the typing", || shell.written()[answered..].ends_with(b"|"));
        answered = shell.written().len();
        shell.print(b"\x1b]11;?\x07");
        wait_until("the answer", || shell.written().ends_with(b"\x07"));
        let answer = String::from_utf8(shell.written().split_off(answered)).unwrap();
        answered = shell.written().len();
        answer
    };
    first.colors("#ffffff", "#112233");
    second.colors("#ffffff", "#445566");
    answer(&mut second);
    assert_eq!(answer(&mut first), "\x1b]11;rgb:1111/2222/3333\x07");
    second.claim(60, 20);
    assert_eq!(answer(&mut second), "\x1b]11;rgb:4444/5555/6666\x07");
    first.colors("#ffffff", "#778899");
    assert_eq!(answer(&mut first), "\x1b]11;rgb:4444/5555/6666\x07");
    second.colors("#ffffff", "+12345");
    second.colors("#ffffff", "#aabbcc");
    assert_eq!(answer(&mut second), "\x1b]11;rgb:aaaa/bbbb/cccc\x07");
}

#[test]
fn input_from_before_a_break_is_dropped() {
    let every = Duration::from_secs(2);
    let pty = FakePtyHost::default();
    let hooks = Hooks {
        stale_after: Some(every - Duration::from_millis(100)),
        ..Hooks::default()
    };
    let c = start_with(pty.clone(), Arc::new(pty), hooks);
    let terminal = c.create(&c.work("work"));
    let mut viewer = c.watch(&terminal);
    viewer.size(80, 24);
    viewer.page();
    let first = Instant::now();
    viewer.wait_for_beat(2);
    let took = first.elapsed();
    assert!(took > every / 2 && took < 2 * every, "{took:?}");
    let input = |data: &str, beat: Value| json!({ "type": "input", "data": data, "beat": beat, "typed": true });
    viewer.say(input("old", json!(1)));
    viewer.say(input("none", Value::Null));
    viewer.say(json!({ "type": "input", "data": "without", "typed": true }));
    viewer.say(input("not yet", json!(1000)));
    viewer.say(input("new", json!(2)));
    wait_until("the input", || !c.shell(0).written().is_empty());
    assert_eq!(c.shell(0).written(), b"new");
    viewer.wait_for_beat(3);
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
