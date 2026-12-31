use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt;
use hub_base::testing::wait_until;
use hub_platform::pty::FakePty;
use serde_json::{Value, json};
use tokio::time::advance;

use super::*;
use crate::display::Display;
use crate::display::tests::display;
use crate::viewer::ToSend;

const STALE_AFTER: Duration = Duration::from_secs(6);
const PIECE: usize = 16 * 1024;

struct Typist {
    viewer: Arc<Viewer>,
    beats: Beats,
    beat: u64,
}

impl Typist {
    fn watch(display: &Display) -> Typist {
        Typist::using(display.join(true))
    }

    fn using(viewer: Arc<Viewer>) -> Typist {
        let beats = Beats::new(STALE_AFTER);
        Typist {
            viewer,
            beat: beats.issue(),
            beats,
        }
    }

    fn understand(&self, message: Value) -> Option<Heard> {
        understand(&message.to_string(), &self.viewer, &self.beats)
    }

    fn input(&self, data: &str, typed: bool) -> Option<Input> {
        let message = json!({
            "type": "input",
            "data": data,
            "beat": self.beat,
            "typed": typed,
        });
        match self.understand(message)? {
            Heard::Input(input) => Some(input),
            _ => panic!("not input"),
        }
    }

    async fn hand_in(&self, data: &str, typed: bool) -> bool {
        let input = self.input(data, typed).expect("dropped");
        hand_in(input, &self.viewer, &self.beats).await
    }
}

fn wait_for(pty: &FakePty, expected: &[u8]) {
    wait_until("the input", || pty.written().len() >= expected.len());
    assert!(pty.written() == expected);
}

#[tokio::test]
async fn input_goes_to_the_shell_in_order() {
    let (display, pty) = display();
    let typists = [Typist::watch(&display), Typist::watch(&display)];
    for data in ["a", "b", "c"] {
        assert!(typists[0].hand_in(data, true).await);
    }
    for (n, data) in ["d", "e", "f", "g"].into_iter().enumerate() {
        assert!(typists[n % 2].hand_in(data, true).await);
    }
    assert!(!typists[0].hand_in("h", false).await);
    wait_for(&pty, b"abcdefgh");
    display.end(crate::db::EndReason::Exit, true);
    assert!(!typists[0].hand_in("i", true).await);
}

#[tokio::test]
async fn what_a_viewer_that_is_no_owner_types_goes_nowhere() {
    let (display, pty) = display();
    let (owner, watcher) = (Typist::watch(&display), Typist::using(display.join(false)));
    assert!(!watcher.hand_in("rm -r .\r", true).await);
    let claim = json!({ "type": "size", "cols": 90, "rows": 25, "claim": true });
    assert!(watcher.understand(claim).is_none());
    assert!(owner.hand_in("ls\r", true).await);
    wait_for(&pty, b"ls\r");
}

#[test]
fn what_is_not_understood_is_dropped() {
    let (display, _pty) = display();
    let typist = Typist::watch(&display);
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
        r##"{"type":"colors","fg":"#ffffff"}"##,
        r##"{"type":"colors","fg":"#ffffff","bg":"+12345"}"##,
        r##"{"type":"colors","fg":"#ffffff","bg":"#+12345"}"##,
        r##"{"type":"colors","fg":"#ffffff","bg":"#fff"}"##,
        r#"{"type":"ack"}"#,
    ] {
        let heard = understand(text, &typist.viewer, &typist.beats);
        assert!(heard.is_none(), "{text}");
    }
    assert!(typist.input(&"x".repeat(PIECE + 1), true).is_none());
    assert!(typist.input(&"x".repeat(PIECE), true).is_some());
    let colors = json!({ "type": "colors", "fg": "#f8f8f2", "bg": "#1b1c18" });
    let Some(Heard::Colors(Colors { fg, bg })) = typist.understand(colors) else {
        panic!("not colors");
    };
    assert_eq!([fg.r, fg.g, fg.b], [0xf8, 0xf8, 0xf2]);
    assert_eq!([bg.r, bg.g, bg.b], [0x1b, 0x1c, 0x18]);
    let ack = typist.understand(json!({ "type": "ack", "bytes": 65536 }));
    assert!(matches!(ack, Some(Heard::Ack { bytes: 65536 })));
}

#[test]
fn sizes_are_kept_in_range() {
    let (display, _pty) = display();
    let typist = Typist::watch(&display);
    let heard = |viewer: &Viewer, cols: u64, rows: u64| {
        let message = json!({ "type": "size", "cols": cols, "rows": rows }).to_string();
        match understand(&message, viewer, &typist.beats)? {
            Heard::Size { size, claim } => {
                assert!(!claim);
                Some((size.cols, size.rows))
            }
            _ => panic!("not a size"),
        }
    };
    let kept = |cols, rows| heard(&typist.viewer, cols, rows);
    assert_eq!(kept(1, 999), Some((2, 300)));
    assert_eq!(kept(9999, 1), Some((500, 1)));
    assert_eq!(kept(120, 30), Some((120, 30)));
    assert_eq!(kept(120, 0), None);
    assert_eq!(kept(0, 30), None);
    assert_eq!(heard(&display.join(false), 120, 30), None);
    let claim = json!({ "type": "size", "cols": 120, "rows": 30, "claim": true });
    let claim = typist.understand(claim);
    assert!(matches!(claim, Some(Heard::Size { claim: true, .. })));
}

#[test]
fn only_the_size_owner_tells_the_focus() {
    let (display, _pty) = display();
    let (owner, other) = (Typist::watch(&display), Typist::watch(&display));
    let size = Size { cols: 80, rows: 30 };
    display.sized(&owner.viewer, size, true).unwrap();
    for signal in ["\x1b[I", "\x1b[O"] {
        assert!(owner.input(signal, false).is_some());
        assert!(other.input(signal, false).is_none());
    }
    assert!(other.input("\x1b[<35;1;1M", false).is_some());
}

#[tokio::test(start_paused = true)]
async fn input_from_before_a_break_is_dropped() {
    let (display, _pty) = display();
    let mut typist = Typist::watch(&display);
    advance(STALE_AFTER).await;
    assert!(typist.input("old", true).is_none());
    typist.beat = 1000;
    assert!(typist.input("not yet", true).is_none());
    let without = json!({ "type": "input", "data": "x", "typed": true });
    assert!(typist.understand(without).is_none());
    let none = json!({ "type": "input", "data": "x", "beat": null, "typed": true });
    assert!(typist.understand(none).is_none());
    typist.beat = typist.beats.issue();
    assert!(typist.input("new", true).is_some());
}

#[tokio::test]
async fn a_shell_that_takes_nothing_stops_only_the_typist() {
    let (display, pty) = display();
    let (typist, other) = (Typist::watch(&display), Typist::watch(&display));
    pty.hold_writes(true);
    let mut typed = String::new();
    for n in 0..64 {
        let paste = format!("{n:<PIECE$}");
        let handed_in = typist.hand_in(&paste, true).now_or_never();
        assert_eq!(handed_in, Some(true), "{n}");
        typed.push_str(&paste);
    }
    let mut one_more = Box::pin(typist.hand_in("one more", true));
    assert_eq!((&mut one_more).now_or_never(), None);
    let by_the_other = other.hand_in("other", true).now_or_never();
    assert_eq!(by_the_other, Some(true));
    other.viewer.stop_waiting_for_a_size();
    display.page(&other.viewer).unwrap();
    display.feed(b"output");
    let mut shown = Vec::new();
    while let Some(next) = other.viewer.next().now_or_never() {
        if let ToSend::Output(piece) = next {
            shown = piece.to_vec();
        }
    }
    assert_eq!(shown, b"output");

    pty.hold_writes(false);
    assert!(one_more.await);
    typed.push_str("otherone more");
    wait_for(&pty, typed.as_bytes());
}

#[tokio::test(start_paused = true)]
async fn a_long_paste_arrives_whole() {
    let (display, pty) = display();
    let typist = Typist::watch(&display);
    let pieces: Vec<_> = (0..80).map(|n| format!("{n:<PIECE$}")).collect();
    pty.hold_writes(true);
    for piece in &pieces[..64] {
        typist.hand_in(piece, true).await;
    }
    let shell_takes_it_late = async {
        advance(STALE_AFTER + Duration::from_secs(1)).await;
        pty.hold_writes(false);
    };
    tokio::join!(typist.hand_in(&pieces[64], true), shell_takes_it_late);
    for piece in &pieces[65..] {
        assert!(typist.hand_in(piece, true).await);
    }
    wait_for(&pty, pieces.concat().as_bytes());
    advance(STALE_AFTER).await;
    assert!(typist.input("old", true).is_none());
}
