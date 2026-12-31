use std::path::Path;

use futures_util::FutureExt;
use hub_base::testing::wait_until;
use hub_platform::pty::{FakePty, FakePtyHost, Open, PtyHost};

use super::*;
use crate::screen::Rgb;
use crate::viewer::ToSend;

const KIB: usize = 1024;

pub(crate) fn display() -> (Arc<Display>, FakePty) {
    let host = FakePtyHost::default();
    let open = Open {
        shell: "cmd",
        cwd: Path::new(""),
        cols: FIRST_SIZE.cols,
        rows: FIRST_SIZE.rows,
        env: &[],
    };
    let opened = host.open(&open).unwrap();
    let display = Display::of(opened.pty, Input::to(opened.writer).unwrap());
    (Arc::new(display), host.opened()[0].clone())
}

pub(crate) fn print_over_a_mebibyte(display: &Display) {
    let line = "0123456789".repeat(24);
    let viewer = display.join(true);
    let wide = Size {
        cols: 250,
        rows: 24,
    };
    display.sized(&viewer, wide, true).unwrap();
    for n in 0..5000 {
        display.feed(format!("{n} {line}\r\n").as_bytes());
    }
}

struct Got {
    size: (u16, u16),
    mine: bool,
    drawing: Vec<u8>,
}

impl Got {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.drawing).into_owned()
    }
}

struct Browser {
    display: Arc<Display>,
    viewer: Arc<Viewer>,
    pages: Vec<Got>,
    is_loading: bool,
    output: Vec<u8>,
    ends: Vec<&'static str>,
    unacked: usize,
}

impl Browser {
    fn watch(display: &Arc<Display>, is_owner: bool) -> Browser {
        Browser {
            display: display.clone(),
            viewer: display.join(is_owner),
            pages: Vec::new(),
            is_loading: false,
            output: Vec::new(),
            ends: Vec::new(),
            unacked: 0,
        }
    }

    fn open(display: &Arc<Display>) -> Browser {
        let mut browser = Browser::watch(display, true);
        browser.size(80, 24, false);
        browser.read();
        browser
    }

    fn size(&self, cols: u16, rows: u16, claim: bool) {
        let size = Size { cols, rows };
        self.display.sized(&self.viewer, size, claim).unwrap();
    }

    fn colors(&self, bg: u8) {
        let color = |n| Rgb { r: n, g: n, b: n };
        let (fg, bg) = (color(0xff), color(bg));
        self.display.colored(&self.viewer, Colors { fg, bg });
    }

    fn read(&mut self) {
        while let Some(next) = self.viewer.next().now_or_never() {
            match next {
                ToSend::Screen => {
                    assert!(!self.is_loading);
                    let page = self.display.page(&self.viewer).unwrap();
                    self.is_loading = true;
                    self.pages.push(Got {
                        size: (page.size.cols, page.size.rows),
                        mine: page.mine,
                        drawing: Vec::new(),
                    });
                }
                ToSend::ScreenEnd => self.is_loading = false,
                ToSend::Output(piece) => {
                    assert!(piece.len() <= 64 * KIB);
                    self.unacked += piece.len();
                    if self.is_loading {
                        self.pages.last_mut().unwrap().drawing.extend(piece);
                    } else {
                        self.output.extend(piece);
                    }
                }
                ToSend::Ended(reason) => self.ends.push(reason.as_str()),
            }
        }
    }

    fn ack(&mut self, bytes: usize) {
        self.viewer.acked(bytes);
        self.unacked -= bytes;
    }

    fn read_as_a_browser(&mut self) {
        self.read();
        while self.unacked >= 64 * KIB {
            self.ack(self.unacked);
            self.read();
        }
    }

    fn last(&self) -> &Got {
        assert!(!self.is_loading);
        self.pages.last().unwrap()
    }
}

#[test]
fn the_first_viewer_gets_its_size() {
    let (display, pty) = display();
    let mut browser = Browser::watch(&display, true);
    browser.read();
    assert!(browser.pages.is_empty());
    browser.size(120, 30, false);
    browser.colors(0x1b);
    browser.read();
    assert_eq!(
        (browser.last().size, browser.last().mine),
        ((120, 30), true)
    );
    assert_eq!(pty.sizes(), [(80, 24), (120, 30)]);
    display.feed(b"after");
    browser.read();
    assert_eq!((browser.pages.len(), &*browser.output), (1, &b"after"[..]));
}

#[test]
fn a_later_viewer_sees_what_came_before() {
    let (display, _pty) = display();
    let mut first = Browser::open(&display);
    let mut screen = Screen::new(80, 24, HISTORY_LINES);
    screen.feed(&first.last().drawing);
    for n in 0..200 {
        display.feed(format!("\x1b[3{}mline {n}\r\n", n % 8).as_bytes());
    }
    display.feed(b"the last line");
    first.read();
    screen.feed(&first.output);

    let (second, third) = (Browser::open(&display), Browser::open(&display));
    assert_eq!(second.last().drawing, third.last().drawing);
    let mut seen = Screen::new(80, 24, HISTORY_LINES);
    seen.feed(&second.last().drawing);
    assert_eq!(seen.snapshot(), screen.snapshot());
    assert!(second.last().text().contains("line 0"));
    assert!(second.last().text().contains("the last line"));
}

fn two_browsers(display: &Arc<Display>) -> [Browser; 2] {
    let mut first = Browser::watch(display, true);
    first.size(100, 30, false);
    let mut second = Browser::watch(display, true);
    second.size(60, 20, false);
    for (browser, mine) in [(&mut first, true), (&mut second, false)] {
        browser.read();
        assert_eq!(
            (browser.last().size, browser.last().mine),
            ((100, 30), mine)
        );
    }
    [first, second]
}

#[test]
fn looking_does_not_change_the_size() {
    let (display, pty) = display();
    let [mut first, mut second] = two_browsers(&display);
    second.size(61, 21, false);
    second.read();
    assert_eq!(second.pages.len(), 1);
    assert_eq!(pty.sizes(), [(80, 24), (100, 30)]);
    first.size(101, 30, false);
    for (browser, mine) in [(&mut first, true), (&mut second, false)] {
        browser.read();
        assert_eq!(
            (browser.last().size, browser.last().mine),
            ((101, 30), mine)
        );
    }
}

#[test]
fn a_claim_takes_the_size() {
    let (display, pty) = display();
    let [mut first, mut second] = two_browsers(&display);
    second.size(60, 20, true);
    for (browser, mine) in [(&mut first, false), (&mut second, true)] {
        browser.read();
        assert_eq!((browser.last().size, browser.last().mine), ((60, 20), mine));
    }
    second.size(60, 20, true);
    second.read();
    assert_eq!(second.pages.len(), 2);
    first.size(60, 20, true);
    for (browser, mine) in [(&mut first, true), (&mut second, false)] {
        browser.read();
        assert_eq!((browser.pages.len(), browser.last().mine), (3, mine));
    }
    assert_eq!(pty.sizes(), [(80, 24), (100, 30), (60, 20)]);
}

#[test]
fn a_size_outlives_its_viewer() {
    let (display, pty) = display();
    let [first, mut second] = two_browsers(&display);
    drop(first);
    second.size(62, 22, false);
    let mut third = Browser::watch(&display, true);
    third.size(63, 23, false);
    second.read();
    third.read();
    assert_eq!((second.pages.len(), third.last().size), (1, (100, 30)));
    drop((second, third));
    let mut alone = Browser::watch(&display, true);
    alone.size(64, 24, false);
    alone.read();
    assert_eq!((alone.last().size, alone.last().mine), ((64, 24), true));
    assert_eq!(pty.sizes(), [(80, 24), (100, 30), (64, 24)]);
}

#[test]
fn colors_are_the_size_owners() {
    let (display, pty) = display();
    let [first, second] = two_browsers(&display);
    let mut answers = String::new();
    let mut is_answered = |color: &str| {
        display.feed(b"\x1b]11;?\x07");
        answers.push_str(&format!("\x1b]11;rgb:{color}/{color}/{color}\x07"));
        wait_until("the answer", || pty.written().len() >= answers.len());
        assert_eq!(String::from_utf8(pty.written()).unwrap(), answers);
    };
    first.colors(0x11);
    second.colors(0x22);
    is_answered("1111");
    second.size(60, 20, true);
    is_answered("2222");
    first.colors(0x33);
    is_answered("2222");
    second.colors(0x44);
    is_answered("4444");
}

const PIECE: usize = 32 * KIB;

fn feed_past_the_limits(display: &Display, slow: &mut Browser, normal: &mut Browser) {
    let mut all = Vec::new();
    for n in 0..80 {
        let piece = format!("{n:<PIECE$}");
        display.feed(piece.as_bytes());
        all.extend(piece.as_bytes());
        slow.read();
        normal.read_as_a_browser();
    }
    assert!(normal.output == all);
    assert!(all.starts_with(&slow.output));
}

#[test]
fn a_slow_viewer_holds_nobody_up() {
    let (display, _pty) = display();
    let (mut slow, mut normal) = (Browser::open(&display), Browser::open(&display));
    feed_past_the_limits(&display, &mut slow, &mut normal);
    let most = 128 * KIB;
    assert!((most - PIECE..=most).contains(&slow.unacked));
    assert_eq!((slow.pages.len(), normal.pages.len()), (1, 1));
}

#[test]
fn a_viewer_that_catches_up_gets_a_screen() {
    let (display, _pty) = display();
    let (mut slow, mut normal) = (Browser::open(&display), Browser::open(&display));
    feed_past_the_limits(&display, &mut slow, &mut normal);
    slow.ack(slow.unacked - 64 * KIB);
    slow.read();
    assert_eq!(slow.pages.len(), 1);
    display.feed(b"the newest");
    slow.ack(1);
    slow.read_as_a_browser();
    assert_eq!(slow.pages.len(), 2);
    assert!(slow.last().text().contains("the newest"));
    slow.output.clear();
    display.feed(b"after");
    slow.read();
    assert_eq!((slow.pages.len(), &*slow.output), (2, &b"after"[..]));
}

#[test]
fn a_big_screen_is_sent_once() {
    let (display, _pty) = display();
    print_over_a_mebibyte(&display);
    let mut browser = Browser::watch(&display, true);
    browser.size(250, 24, false);
    let mut printed = String::new();
    for n in 0..20 {
        browser.read();
        assert!(browser.is_loading && browser.unacked > 64 * KIB);
        let line = format!("new {n}\r\n");
        display.feed(line.as_bytes());
        printed.push_str(&line);
        browser.ack(32 * KIB);
    }
    browser.read_as_a_browser();
    assert!(browser.last().drawing.len() > 1024 * KIB);
    assert_eq!(browser.pages.len(), 1);
    assert_eq!(browser.output, printed.as_bytes());
}

#[test]
fn only_the_newest_screen_is_sent() {
    let (display, _pty) = display();
    print_over_a_mebibyte(&display);
    let mut browser = Browser::watch(&display, true);
    browser.size(250, 24, false);
    browser.read();
    assert!(browser.is_loading);
    for cols in [251, 252, 253] {
        browser.size(cols, 24, true);
        browser.read();
    }
    assert_eq!(browser.pages.len(), 1);
    browser.read_as_a_browser();
    let sizes: Vec<_> = browser.pages.iter().map(|page| page.size.0).collect();
    assert_eq!(sizes, [250, 253]);
    assert!(!browser.is_loading);
}

#[test]
fn the_last_screen_stays_after_the_shell_ended() {
    let (display, pty) = display();
    let mut browser = Browser::open(&display);
    display.end(EndReason::Exit, true);
    display.feed(b"bye");
    browser.read();
    assert_eq!((&*browser.output, browser.ends.len()), (&b"bye"[..], 0));
    display.output_is_over();
    browser.read();
    assert_eq!(browser.ends, ["exit"]);

    let mut later = Browser::watch(&display, false);
    later.read();
    assert!(later.last().text().contains("bye"));
    assert_eq!(later.ends, ["exit"]);
    browser.size(100, 40, true);
    browser.read();
    assert_eq!((browser.pages.len(), pty.sizes()), (1, vec![(80, 24)]));
}

#[test]
fn the_end_is_told_once_when_programs_are_left() {
    let (display, _pty) = display();
    let mut browser = Browser::open(&display);
    display.end(EndReason::Exit, false);
    display.feed(b"from a program left behind");
    display.output_is_over();
    browser.read();
    assert_eq!(browser.ends, ["exit"]);
    assert_eq!(browser.output, b"from a program left behind");
}
