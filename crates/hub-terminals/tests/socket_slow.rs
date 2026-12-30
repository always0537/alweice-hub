#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use hub_terminals::Hooks;
use serde_json::{Value, json};

const KIB: usize = 1024;

fn start_with_quick_beats(hooks: Hooks) -> TestCore {
    let pty = FakePtyHost::default();
    let hooks = Hooks {
        beat_every: Some(Duration::from_millis(200)),
        ..hooks
    };
    start_with(pty.clone(), Arc::new(pty), hooks)
}

fn watch(c: &TestCore, terminal: &Value) -> (Viewer, usize) {
    let mut viewer = c.watch(terminal);
    viewer.size(80, 24);
    let length = viewer.page().drawing.len();
    (viewer, length)
}

fn ack_and_wait(c: &TestCore, viewer: &mut Viewer, bytes: usize) {
    let before = c.shell(0).written().len();
    viewer.ack(bytes);
    viewer.type_in("x");
    wait_until("the ack", || c.shell(0).written().len() > before);
}

const PIECE: usize = 32 * KIB;
const PIECES_WITHOUT_ACK: usize = 3;

fn print_past_the_limit(c: &TestCore, slow: &mut Viewer, normal: &mut Viewer) {
    for n in 0..80 {
        let piece = format!("{n:<PIECE$}");
        c.shell(0).print(piece.as_bytes());
        assert_eq!(normal.output(PIECE), piece.as_bytes());
        normal.ack(PIECE);
        if n < PIECES_WITHOUT_ACK {
            assert_eq!(slow.output(PIECE), piece.as_bytes());
        }
    }
    assert_eq!(slow.output_until_quiet(), b"");
}

#[test]
fn a_slow_viewer_holds_nobody_up() {
    let c = start_with_quick_beats(patient());
    let terminal = c.create(&c.work("work"));
    let (mut slow, first_page) = watch(&c, &terminal);
    let (mut normal, _) = watch(&c, &terminal);
    print_past_the_limit(&c, &mut slow, &mut normal);
    let sent = first_page + PIECES_WITHOUT_ACK * PIECE;
    assert!((sent..sent + PIECE).contains(&(128 * KIB)), "{sent}");
}

#[test]
fn a_viewer_that_catches_up_gets_a_screen() {
    let c = start_with_quick_beats(patient());
    let terminal = c.create(&c.work("work"));
    let (mut slow, first_page) = watch(&c, &terminal);
    let (mut normal, _) = watch(&c, &terminal);
    print_past_the_limit(&c, &mut slow, &mut normal);
    slow.ack(first_page + PIECES_WITHOUT_ACK * PIECE - 64 * KIB);
    assert_eq!(slow.output_until_quiet(), b"");
    c.shell(0).print(b"the newest");
    normal.output("the newest".len());
    slow.ack(1);
    let page = slow.page();
    assert!(page.text().contains("the newest"));
    assert_eq!(page.drawing, watch_page(&c, &terminal).drawing);
    ack_and_wait(&c, &mut slow, page.drawing.len());
    c.shell(0).print(b"after");
    assert_eq!(slow.output(5), b"after");
}

fn watch_page(c: &TestCore, terminal: &Value) -> Page {
    let mut viewer = c.watch(terminal);
    viewer.size(80, 24);
    viewer.page()
}

fn print_a_long_history(c: &TestCore, terminal: &Value) {
    let line = "0123456789".repeat(12);
    let lines: String = (0..5000).map(|n| format!("{n} {line}\r\n")).collect();
    c.shell(0).print(lines.as_bytes());
    wait_until("the output", || c.shown(terminal).contains("4999 0123"));
}

#[test]
fn a_big_screen_is_sent_once() {
    const TIMES: usize = 20;
    let c = start_with_quick_beats(patient());
    let terminal = c.create(&c.work("work"));
    print_a_long_history(&c, &terminal);
    let (mut viewer, length) = watch(&c, &terminal);
    assert!(length > 512 * KIB, "{length}");
    let (mut normal, length_too) = watch(&c, &terminal);
    normal.ack(length_too);
    let mut printed = String::new();
    for n in 0..TIMES {
        let line = format!("new {n}\r\n");
        c.shell(0).print(line.as_bytes());
        assert_eq!(normal.output(line.len()), line.as_bytes());
        printed.push_str(&line);
        viewer.ack(length.div_ceil(TIMES));
    }
    assert_eq!(viewer.output(printed.len()), printed.as_bytes());
    assert_eq!(viewer.output_until_quiet(), b"");
}

#[test]
fn only_the_newest_screen_is_sent() {
    let c = start_with_quick_beats(patient());
    let terminal = c.create(&c.work("work"));
    print_a_long_history(&c, &terminal);

    let mut viewer = c.watch(&terminal);
    viewer.claim(140, 30);
    let page = viewer.page();
    assert!(page.drawing.len() > 512 * KIB, "{}", page.drawing.len());
    for cols in [141, 142, 143] {
        viewer.claim(cols, 30);
    }
    wait_until("the sizes", || c.shell(0).sizes().ends_with(&[(143, 30)]));
    assert_eq!(viewer.output_until_quiet(), b"");
    viewer.ack(page.drawing.len());
    let newest = viewer.page();
    assert_eq!(newest.cols, 143);
    ack_and_wait(&c, &mut viewer, newest.drawing.len());
    assert_eq!(viewer.output_until_quiet(), b"");
    c.shell(0).print(b"after");
    assert_eq!(viewer.output(5), b"after");
}

#[test]
fn a_shell_that_takes_nothing_stops_only_the_typist() {
    let c = start_with_quick_beats(Hooks::default());
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let (mut typist, _) = watch(&c, &terminal);
    let (mut other, _) = watch(&c, &terminal);
    shell.hold_writes(true);
    let mut typed = String::new();
    for n in 0..64 {
        let paste = format!("{n:<0$}", 16 * KIB);
        typist.type_in(&paste);
        typed.push_str(&paste);
    }
    typist.claim(90, 24);
    assert_eq!(other.page().cols, 90);
    typist.type_in("one more");
    typed.push_str("one more");
    typist.claim(91, 24);
    shell.print(b"output");
    assert_eq!(other.output_until_quiet(), b"output");
    assert_eq!(shell.sizes(), [(80, 24), (90, 24)]);

    shell.hold_writes(false);
    assert_eq!(other.page().cols, 91);
    wait_until("the input", || shell.written().len() >= typed.len());
    assert_eq!(shell.written(), typed.as_bytes());
}

#[test]
fn a_long_paste_arrives_whole() {
    let stale_after = Duration::from_secs(2);
    let c = start_with_quick_beats(Hooks {
        stale_after: Some(stale_after),
        ..Hooks::default()
    });
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    let (mut viewer, _) = watch(&c, &terminal);
    let old = viewer.beat;
    let pieces: Vec<_> = (0..80).map(|n| format!("{n:<0$}", 16 * KIB)).collect();
    shell.hold_writes(true);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(stale_after + Duration::from_secs(1));
            shell.hold_writes(false);
        });
        pieces.iter().for_each(|piece| viewer.type_in(piece));
    });
    let mut typed = pieces.concat();
    wait_until("the paste", || shell.written().len() >= typed.len());
    assert_eq!(shell.written(), typed.as_bytes());

    let until = Instant::now() + stale_after;
    while Instant::now() < until {
        viewer.wait_for_beat(viewer.beat + 1);
    }
    viewer.say(json!({ "type": "input", "data": "old", "beat": old, "typed": true }));
    viewer.type_in("new");
    typed.push_str("new");
    wait_until("the input", || shell.written().len() >= typed.len());
    assert_eq!(shell.written(), typed.as_bytes());
}
