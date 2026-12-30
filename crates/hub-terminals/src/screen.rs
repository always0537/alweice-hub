//! What a terminal shows: the screen, its recent history, and the answers to what programs ask the
//! terminal.
//!
//! Only the Hub answers the programs. A browser that answered too would type into the command line.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, MIN_COLUMNS, MIN_SCREEN_LINES, Osc52};
pub use alacritty_terminal::vte::ansi::Rgb;
use alacritty_terminal::vte::ansi::{NamedColor, Processor, Timeout};
use alacritty_terminal::vte::{Parser, Perform};

#[cfg(test)]
mod tests;

/// The colors of the Hub's dark theme, until [`Screen::set_colors`].
const FOREGROUND: Rgb = rgb(0xf8f8f2);
const BACKGROUND: Rgb = rgb(0x1b1c18);

/// The first 16 colors of xterm.js 6.0.0, which draws the terminal in the browser.
const ANSI: [Rgb; 16] = [
    rgb(0x2e3436),
    rgb(0xcc0000),
    rgb(0x4e9a06),
    rgb(0xc4a000),
    rgb(0x3465a4),
    rgb(0x75507b),
    rgb(0x06989a),
    rgb(0xd3d7cf),
    rgb(0x555753),
    rgb(0xef2929),
    rgb(0x8ae234),
    rgb(0xfce94f),
    rgb(0x729fcf),
    rgb(0xad7fa8),
    rgb(0x34e2e2),
    rgb(0xeeeeec),
];

const fn rgb(hex: u32) -> Rgb {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgb { r, g, b }
}

/// A terminal's screen and history, kept up to date by [`feed`](Self::feed).
pub struct Screen {
    term: Term<Questions>,
    processor: Processor<NeverHold>,
    watch: Watch,
    questions: Receiver<Event>,
    foreground: Rgb,
    background: Rgb,
}

impl Screen {
    /// An empty terminal that keeps up to `history` lines above the screen. The smallest one has
    /// two columns, the width of a wide character, and one row.
    pub fn new(cols: u16, rows: u16, history: usize) -> Screen {
        let (sender, questions) = channel();
        let config = Config {
            scrolling_history: history,
            osc52: Osc52::Disabled,
            kitty_keyboard: false,
            ..Config::default()
        };
        Screen {
            term: Term::new(config, &Size::new(cols, rows), Questions(sender)),
            processor: Processor::new(),
            watch: Watch::default(),
            questions,
            foreground: FOREGROUND,
            background: BACKGROUND,
        }
    }

    /// Takes in what the programs wrote. Returns the answers to what they asked, to be written back
    /// to them.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut answers = Vec::new();
        let mut start = 0;
        for (i, byte) in bytes.iter().enumerate() {
            // A question about a color is answered before a later sequence changes that color.
            if self.watch.advance(*byte) {
                self.processor.advance(&mut self.term, &bytes[start..=i]);
                self.answer(&mut answers);
                start = i + 1;
            }
        }
        self.processor.advance(&mut self.term, &bytes[start..]);
        self.answer(&mut answers);
        answers
    }

    /// Changes the size; lines that no longer fit wrap, and wrapped ones that now fit are joined.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(Size::new(cols, rows));
    }

    /// The colors the browser draws with, for the programs that ask.
    pub fn set_colors(&mut self, fg: Rgb, bg: Rgb) {
        self.foreground = fg;
        self.background = bg;
    }

    fn answer(&self, answers: &mut Vec<u8>) {
        for question in self.questions.try_iter() {
            match question {
                Event::PtyWrite(answer) => answers.extend(answer.into_bytes()),
                Event::ColorRequest(index, answer) => {
                    answers.extend(answer(self.color(index)).into_bytes());
                }
                _ => {}
            }
        }
    }

    fn color(&self, index: usize) -> Rgb {
        if let Some(changed) = self.term.colors()[index] {
            return changed;
        }
        if let Ok(index) = u8::try_from(index) {
            return palette(index);
        }
        if index == NamedColor::Background as usize {
            return self.background;
        }
        // The cursor has the color of the text.
        self.foreground
    }
}

/// The color of `index` as long as no program changed it.
fn palette(index: u8) -> Rgb {
    match index {
        0..16 => ANSI[usize::from(index)],
        16..232 => {
            let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step };
            let cube = index - 16;
            Rgb {
                r: level(cube / 36),
                g: level(cube / 6 % 6),
                b: level(cube % 6),
            }
        }
        232.. => {
            let gray = 8 + 10 * (index - 232);
            Rgb {
                r: gray,
                g: gray,
                b: gray,
            }
        }
    }
}

/// Passes on the events that are questions of a program. The others (title, bell, clipboard, the
/// size in pixels) get no answer.
struct Questions(Sender<Event>);

impl EventListener for Questions {
    fn send_event(&self, event: Event) {
        if matches!(event, Event::PtyWrite(_) | Event::ColorRequest(..)) {
            // Fails only while the `Screen` that has the other end is dropped.
            let _ = self.0.send(event);
        }
    }
}

/// Never holds back a synchronized update (`CSI ? 2026 h`): the screen must have all the output that
/// came in.
#[derive(Default)]
struct NeverHold;

impl Timeout for NeverHold {
    fn set_timeout(&mut self, _: Duration) {}

    fn clear_timeout(&mut self) {}

    fn pending_timeout(&self) -> bool {
        false
    }
}

/// Reads the output a second time, for what `Term` does not tell.
#[derive(Default)]
struct Watch {
    parser: Parser,
    seen: Seen,
}

impl Watch {
    /// Whether `byte` ended an OSC.
    fn advance(&mut self, byte: u8) -> bool {
        self.seen.osc = false;
        self.parser.advance(&mut self.seen, &[byte]);
        self.seen.osc
    }
}

/// What the last byte did.
#[derive(Default)]
struct Seen {
    osc: bool,
}

impl Perform for Seen {
    fn osc_dispatch(&mut self, _: &[&[u8]], _: bool) {
        self.osc = true;
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Size {
    /// `Term` panics or never ends below these sizes.
    fn new(cols: u16, rows: u16) -> Size {
        Size {
            cols: usize::from(cols).max(MIN_COLUMNS),
            rows: usize::from(rows).max(MIN_SCREEN_LINES),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}
