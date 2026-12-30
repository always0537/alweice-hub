use std::ops::Range;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Cursor, Dimensions, Grid};
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::term::{Config, MIN_COLUMNS, MIN_SCREEN_LINES, Osc52, TermMode};
pub use alacritty_terminal::vte::ansi::Rgb;
use alacritty_terminal::vte::ansi::{
    CharsetIndex, CursorShape, CursorStyle, NamedColor, Processor, Timeout,
};
use alacritty_terminal::vte::{Params, Parser, Perform};

mod draw;
mod resize;
#[cfg(test)]
mod tests;

use draw::Drawing;

const DARK_THEME_FOREGROUND: Rgb = rgb(0xf8f8f2);
const DARK_THEME_BACKGROUND: Rgb = rgb(0x1b1c18);

// The defaults of xterm.js 6.0.0.
const ANSI_COLORS: [Rgb; 16] = [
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

const CURSOR_NO_PROGRAM_CAN_CHOOSE: CursorStyle = CursorStyle {
    shape: CursorShape::HollowBlock,
    blinking: false,
};

const ESC: u8 = 0x1b;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const SO: u8 = 0x0e;
const SI: u8 = 0x0f;

const MAX_UNFINISHED_BYTES: usize = 1024 * 1024;

const fn rgb(hex: u32) -> Rgb {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgb { r, g, b }
}

pub struct Screen {
    term: Term<QuestionSender>,
    processor: Processor<NeverHold>,
    watch: SequenceWatch,
    questions: Receiver<Event>,
    foreground: Rgb,
    background: Rgb,
}

impl Screen {
    pub fn new(cols: u16, rows: u16, history: usize) -> Screen {
        let (sender, questions) = channel();
        let config = Config {
            scrolling_history: history,
            default_cursor_style: CURSOR_NO_PROGRAM_CAN_CHOOSE,
            osc52: Osc52::Disabled,
            kitty_keyboard: false,
            ..Config::default()
        };
        let size = Size::new(cols, rows);
        Screen {
            term: Term::new(config, &size, QuestionSender(sender)),
            processor: Processor::new(),
            watch: SequenceWatch::new(size.rows),
            questions,
            foreground: DARK_THEME_FOREGROUND,
            background: DARK_THEME_BACKGROUND,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut answers = Vec::new();
        let mut start = 0;
        for (i, byte) in bytes.iter().enumerate() {
            if self.watch.ends_osc(*byte) {
                self.processor.advance(&mut self.term, &bytes[start..=i]);
                self.answer(&mut answers);
                start = i + 1;
            }
        }
        self.processor.advance(&mut self.term, &bytes[start..]);
        self.answer(&mut answers);
        answers
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size::new(cols, rows);
        if (size.cols, size.rows) == (self.term.columns(), self.term.screen_lines()) {
            return;
        }
        self.watch.seen.resize(size.rows);
        // `Term` gives access only to the screen in use, and `swap_alt` empties the second one.
        let second = self.term.mode().contains(TermMode::ALT_SCREEN).then(|| {
            let second = self.term.grid().clone();
            self.term.swap_alt();
            second
        });
        let placeholder = Grid::new(self.term.screen_lines(), self.term.columns(), 0);
        let mut first = std::mem::replace(self.term.grid_mut(), placeholder);
        resize::first_screen(&mut first, size.rows, size.cols);
        self.term.resize(size);
        *self.term.grid_mut() = first;
        if let Some(mut second) = second {
            let first = self.term.grid();
            resize::second_screen(&mut second, first.screen_lines(), first.columns());
            self.term.swap_alt();
            *self.term.grid_mut() = second;
        }
    }

    pub fn set_colors(&mut self, fg: Rgb, bg: Rgb) {
        self.foreground = fg;
        self.background = bg;
    }

    pub fn snapshot(&mut self) -> Vec<u8> {
        let active_charset = self.watch.seen.active_charset;
        let mut drawing = Drawing::new(active_charset);
        drawing.colors(self.term.colors());
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            // `Term` gives access only to the screen in use, and `swap_alt` empties the second one.
            let second = self.term.grid().clone();
            self.term.swap_alt();
            drawing.rows(self.term.grid());
            drawing.cursor(self.term.grid());
            self.term.swap_alt();
            *self.term.grid_mut() = second;
            drawing.enter_second_screen();
        } else {
            let second = self.empty_second_screen();
            if second.saved_cursor != Cursor::default() {
                drawing.enter_second_screen();
                drawing.save_cursor(&second);
                drawing.leave_second_screen();
            }
        }
        let grid = self.term.grid();
        drawing.rows(grid);
        drawing.save_cursor(grid);
        drawing.scroll_region(self.watch.seen.scroll_region);
        drawing.modes(*self.term.mode());
        drawing.cursor_style(self.term.cursor_style());
        match self.rows_the_cursor_is_kept_in() {
            Some(rows) => drawing.cursor_in_origin_mode(grid, rows),
            None => drawing.cursor(grid),
        }
        let mut output = drawing.finish();
        output.extend(&self.watch.unfinished);
        output
    }

    fn empty_second_screen(&mut self) -> Grid<Cell> {
        // `swap_alt` overwrites the cursor saved on the first screen.
        let saved_on_first_screen = self.term.grid().saved_cursor.clone();
        self.term.swap_alt();
        let second = self.term.grid().clone();
        self.term.swap_alt();
        self.term.grid_mut().saved_cursor = saved_on_first_screen;
        second
    }

    fn rows_the_cursor_is_kept_in(&self) -> Option<Range<usize>> {
        if !self.term.mode().contains(TermMode::ORIGIN) {
            return None;
        }
        let rows = self.term.screen_lines();
        Some(match self.watch.seen.scroll_region {
            Some((top, bottom)) => (usize::from(top) - 1).min(rows)..usize::from(bottom).min(rows),
            None => 0..rows,
        })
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
            return unchanged_color(index);
        }
        if index == NamedColor::Background as usize {
            return self.background;
        }
        self.foreground
    }
}

fn unchanged_color(index: u8) -> Rgb {
    match index {
        0..16 => ANSI_COLORS[usize::from(index)],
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

struct QuestionSender(Sender<Event>);

impl EventListener for QuestionSender {
    fn send_event(&self, event: Event) {
        if matches!(event, Event::PtyWrite(_) | Event::ColorRequest(..)) {
            let _ = self.0.send(event);
        }
    }
}

#[derive(Default)]
struct NeverHold;

impl Timeout for NeverHold {
    fn set_timeout(&mut self, _: Duration) {}

    fn clear_timeout(&mut self) {}

    fn pending_timeout(&self) -> bool {
        false
    }
}

struct SequenceWatch {
    parser: Parser,
    seen: ByteEffects,
    unfinished: Vec<u8>,
}

impl SequenceWatch {
    fn new(rows: usize) -> SequenceWatch {
        SequenceWatch {
            parser: Parser::new(),
            seen: ByteEffects {
                rows,
                scroll_region: None,
                active_charset: CharsetIndex::G0,
                last: Effect::Nothing,
            },
            unfinished: Vec::new(),
        }
    }

    fn ends_osc(&mut self, byte: u8) -> bool {
        self.seen.last = Effect::Nothing;
        self.parser.advance(&mut self.seen, &[byte]);
        match (byte, self.seen.last) {
            (ESC, _) => {
                self.unfinished.clear();
                self.unfinished.push(byte);
            }
            (CAN | SUB, _) => self.unfinished.clear(),
            (_, Effect::EndOfSequence | Effect::EndOfOsc) => {
                self.unfinished.clear();
                if starts_utf8_character(byte) {
                    self.unfinished.push(byte);
                }
            }
            (_, Effect::ControlCharacter) => {}
            (_, Effect::Nothing) => {
                if self.unfinished.len() < MAX_UNFINISHED_BYTES {
                    self.unfinished.push(byte);
                }
            }
        }
        self.seen.last == Effect::EndOfOsc
    }
}

fn starts_utf8_character(byte: u8) -> bool {
    matches!(byte, 0xc2..=0xf4)
}

struct ByteEffects {
    rows: usize,
    scroll_region: Option<(u16, u16)>,
    active_charset: CharsetIndex,
    last: Effect,
}

#[derive(Clone, Copy, PartialEq)]
enum Effect {
    Nothing,
    ControlCharacter,
    EndOfSequence,
    EndOfOsc,
}

impl ByteEffects {
    fn resize(&mut self, rows: usize) {
        self.rows = rows;
        self.scroll_region = None;
    }
}

impl Perform for ByteEffects {
    fn print(&mut self, _: char) {
        self.last = Effect::EndOfSequence;
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            SO => self.active_charset = CharsetIndex::G1,
            SI => self.active_charset = CharsetIndex::G0,
            _ => {}
        }
        if self.last == Effect::Nothing {
            self.last = Effect::ControlCharacter;
        }
    }

    fn unhook(&mut self) {
        self.last = Effect::EndOfSequence;
    }

    fn osc_dispatch(&mut self, _: &[&[u8]], _: bool) {
        self.last = Effect::EndOfOsc;
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        self.last = Effect::EndOfSequence;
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
                    self.scroll_region = Some((top, bottom));
                }
            }
            // `Term` resets the scroll region on DECCOLM (80 or 132 columns).
            ('h' | 'l', [b'?']) if params.any(|mode| mode == 3) => self.scroll_region = None,
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _: bool, byte: u8) {
        self.last = Effect::EndOfSequence;
        if (byte, intermediates) == (b'c', &[]) {
            self.scroll_region = None;
            self.active_charset = CharsetIndex::G0;
        }
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Size {
    // `Term` panics or never ends below these sizes.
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
