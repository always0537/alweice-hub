use std::path::Path;

use futures_util::FutureExt;
use hub_platform::pty::{FakePtyHost, Open, PtyHost};

use super::{Display, EndReason, Input, Viewer};
use crate::viewer::ToSend;

fn display() -> Display {
    let open = Open {
        shell: "cmd",
        cwd: Path::new(""),
        cols: 80,
        rows: 24,
        env: &[],
    };
    let opened = FakePtyHost::default().open(&open).unwrap();
    Display::of(opened.pty, Input::to(opened.writer).unwrap())
}

fn sent(display: &Display, viewer: &Viewer) -> Vec<&'static str> {
    let mut sent = Vec::new();
    while let Some(next) = viewer.next().now_or_never() {
        sent.push(match next {
            ToSend::Screen => {
                display.page(viewer).unwrap();
                "screen"
            }
            ToSend::ScreenEnd => "screen end",
            ToSend::Output(_) => "output",
            ToSend::Ended(_) => "ended",
        });
    }
    sent
}

#[test]
fn the_end_waits_for_the_last_output() {
    let display = display();
    let viewer = display.join(false);
    assert_eq!(sent(&display, &viewer), ["screen", "output", "screen end"]);
    display.end(EndReason::Exit, true);
    display.feed(b"bye");
    assert_eq!(sent(&display, &viewer), ["output"]);
    display.output_is_over();
    assert_eq!(sent(&display, &viewer), ["ended"]);
}

#[test]
fn the_end_is_told_once_when_programs_are_left() {
    let display = display();
    let viewer = display.join(false);
    assert_eq!(sent(&display, &viewer), ["screen", "output", "screen end"]);
    display.end(EndReason::Exit, false);
    assert_eq!(sent(&display, &viewer), ["ended"]);
    display.feed(b"from a program left behind");
    display.output_is_over();
    assert_eq!(sent(&display, &viewer), ["output"]);
}
