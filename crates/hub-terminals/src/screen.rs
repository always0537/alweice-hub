//! What a terminal shows: the screen, its recent history, and the answers to what programs ask the
//! terminal.
//!
//! Only the Hub answers the programs. A browser that answered too would type into the command line.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, MIN_COLUMNS, MIN_SCREEN_LINES, Osc52, TermMode};
pub use alacritty_terminal::vte::ansi::Rgb;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, NamedColor, Processor, Timeout};
use alacritty_terminal::vte::{Params, Parser, Perform};

mod draw;
#[cfg(test)]
mod tests;

use draw::Drawing;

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

/// The cursor as long as no program chose a shape. No program can choose this one, so
/// [`Screen::snapshot`] can leave the cursor the user prefers in the browser alone.
const NO_SHAPE: CursorStyle = CursorStyle {
    shape: CursorShape::HollowBlock,
    blinking: false,
};

/// The most that is kept of a character or control sequence whose end has not come.
const UNFINISHED_BYTES: usize = 1024 * 1024;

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
            default_cursor_style: NO_SHAPE,
            osc52: Osc52::Disabled,
            kitty_keyboard: false,
            ..Config::default()
        };
        let size = Size::new(cols, rows);
        Screen {
            term: Term::new(config, &size, Questions(sender)),
            processor: Processor::new(),
            watch: Watch::new(size.rows),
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
        let size = Size::new(cols, rows);
        if (size.cols, size.rows) == (self.term.columns(), self.term.screen_lines()) {
            return;
        }
        self.watch.seen.resize(size.rows);
        self.term.resize(size);

        // The second screen does not wrap its lines anew, which leaves a cursor that waited behind
        // the last column in the middle of a wider row. There is room for the next character now.
        let last_column = self.term.last_column();
        let cursor = &mut self.term.grid_mut().cursor;
        if cursor.input_needs_wrap && cursor.point.column < last_column {
            cursor.input_needs_wrap = false;
            cursor.point.column += 1;
        }
    }

    /// The colors the browser draws with, for the programs that ask.
    pub fn set_colors(&mut self, fg: Rgb, bg: Rgb) {
        self.foreground = fg;
        self.background = bg;
    }

    /// The output that makes an empty terminal of the same size show the same, history included, and
    /// go on the same with the output that comes next.
    ///
    /// Not in it: the saved cursor (`ESC 7`), tab stops, character sets, the title, links (OSC 8)
    /// and the character that `CSI b` repeats.
    pub fn snapshot(&mut self) -> Vec<u8> {
        let mut drawing = Drawing::new();
        drawing.colors(self.term.colors());
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            // `Term` shows only the screen in use, and empties the second one on the way back to it.
            let second = self.term.grid().clone();
            self.term.swap_alt();
            drawing.rows(self.term.grid());
            // Where it is again when the program leaves the second screen.
            drawing.cursor(self.term.grid(), 0);
            self.term.swap_alt();
            *self.term.grid_mut() = second;
            drawing.second_screen();
        }
        drawing.rows(self.term.grid());
        let mode = *self.term.mode();
        drawing.scroll_region(self.watch.seen.region);
        drawing.modes(mode);
        drawing.cursor_style(self.term.cursor_style());
        let first_row = match self.watch.seen.region {
            Some((top, _)) if mode.contains(TermMode::ORIGIN) => usize::from(top) - 1,
            _ => 0,
        };
        drawing.cursor(self.term.grid(), first_row);
        let mut output = drawing.finish();
        output.extend(&self.watch.unfinished);
        output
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
struct Watch {
    parser: Parser,
    seen: Seen,
    /// The start of a character or control sequence whose end has not come.
    unfinished: Vec<u8>,
}

impl Watch {
    fn new(rows: usize) -> Watch {
        Watch {
            parser: Parser::new(),
            seen: Seen {
                rows,
                region: None,
                did: Did::Nothing,
            },
            unfinished: Vec::new(),
        }
    }

    /// Whether `byte` ended an OSC.
    fn advance(&mut self, byte: u8) -> bool {
        self.seen.did = Did::Nothing;
        self.parser.advance(&mut self.seen, &[byte]);
        match (byte, self.seen.did) {
            // It cuts off what came before, or is the first half of the end (`ESC \`) of what
            // already took effect.
            (0x1b, _) => {
                self.unfinished.clear();
                self.unfinished.push(byte);
            }
            (0x18 | 0x1a, _) => self.unfinished.clear(),
            (_, Did::Finished | Did::Osc) => {
                self.unfinished.clear();
                // It cut off an unfinished character and starts the next one.
                if matches!(byte, 0xc2..=0xf4) {
                    self.unfinished.push(byte);
                }
            }
            // A line feed or the like in the middle of a sequence works at once and does not end
            // the sequence. Kept, it would work twice.
            (_, Did::Executed) => {}
            (_, Did::Nothing) => {
                if self.unfinished.len() < UNFINISHED_BYTES {
                    self.unfinished.push(byte);
                }
            }
        }
        self.seen.did == Did::Osc
    }
}

struct Seen {
    rows: usize,
    /// The first and last row of the scroll region, counted from 1; `None` for the whole screen.
    region: Option<(u16, u16)>,
    did: Did,
}

/// What the last byte did.
#[derive(Clone, Copy, PartialEq)]
enum Did {
    Nothing,
    Executed,
    Finished,
    Osc,
}

impl Seen {
    fn resize(&mut self, rows: usize) {
        self.rows = rows;
        self.region = None;
    }
}

impl Perform for Seen {
    fn print(&mut self, _: char) {
        self.did = Did::Finished;
    }

    fn execute(&mut self, _: u8) {
        // A line feed right after an unfinished character is executed too, but it ends that one.
        if self.did == Did::Nothing {
            self.did = Did::Executed;
        }
    }

    fn unhook(&mut self) {
        self.did = Did::Finished;
    }

    fn osc_dispatch(&mut self, _: &[&[u8]], _: bool) {
        self.did = Did::Osc;
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        self.did = Did::Finished;
        if ignore {
            return;
        }
        let mut params = params.iter().map(|param| param[0]);
        match (action, intermediates) {
            ('r', []) => {
                let top = params.next().unwrap_or(0).max(1);
                let bottom = match params.next() {
                    None | Some(0) => self.rows as u16,
                    Some(bottom) => bottom,
                };
                if top < bottom {
                    self.region = Some((top, bottom));
                }
            }
            // Changing between 80 and 132 columns: `Term` keeps its size, but resets the region.
            ('h' | 'l', [b'?']) if params.any(|mode| mode == 3) => self.region = None,
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _: bool, byte: u8) {
        self.did = Did::Finished;
        if (byte, intermediates) == (b'c', &[]) {
            self.region = None;
        }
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
