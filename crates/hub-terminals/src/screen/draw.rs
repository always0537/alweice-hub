//! Writes what a terminal shows as the output that draws it again, for `Term` and for xterm.js.

use std::io::Write as _;

use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::{COUNT, Colors};
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, NamedColor};

/// What the user sees of a cell's flags, with the SGR code of each. The other flags say how the
/// cell belongs to its neighbors.
const LOOKS: [(Flags, &str); 11] = [
    (Flags::BOLD, "1"),
    (Flags::DIM, "2"),
    (Flags::ITALIC, "3"),
    (Flags::UNDERLINE, "4"),
    (Flags::DOUBLE_UNDERLINE, "4:2"),
    (Flags::UNDERCURL, "4:3"),
    (Flags::DOTTED_UNDERLINE, "4:4"),
    (Flags::DASHED_UNDERLINE, "4:5"),
    (Flags::INVERSE, "7"),
    (Flags::HIDDEN, "8"),
    (Flags::STRIKEOUT, "9"),
];

/// The modes a reset turns off, with what turns each on.
const OFF_AT_FIRST: [(TermMode, &str); 12] = [
    (TermMode::BRACKETED_PASTE, "\x1b[?2004h"),
    (TermMode::APP_CURSOR, "\x1b[?1h"),
    (TermMode::APP_KEYPAD, "\x1b="),
    (TermMode::MOUSE_REPORT_CLICK, "\x1b[?1000h"),
    (TermMode::MOUSE_DRAG, "\x1b[?1002h"),
    (TermMode::MOUSE_MOTION, "\x1b[?1003h"),
    (TermMode::UTF8_MOUSE, "\x1b[?1005h"),
    (TermMode::SGR_MOUSE, "\x1b[?1006h"),
    (TermMode::FOCUS_IN_OUT, "\x1b[?1004h"),
    (TermMode::ORIGIN, "\x1b[?6h"),
    (TermMode::INSERT, "\x1b[4h"),
    (TermMode::LINE_FEED_NEW_LINE, "\x1b[20h"),
];

/// The modes a reset turns on, with what turns each off.
const ON_AT_FIRST: [(TermMode, &str); 4] = [
    (TermMode::LINE_WRAP, "\x1b[?7l"),
    (TermMode::SHOW_CURSOR, "\x1b[?25l"),
    (TermMode::ALTERNATE_SCROLL, "\x1b[?1007l"),
    (TermMode::URGENCY_HINTS, "\x1b[?1042l"),
];

/// The colors and attributes text is drawn with.
#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: Color,
    bg: Color,
    underline: Option<Color>,
    looks: Flags,
}

impl Style {
    const PLAIN: Style = Style {
        fg: Color::Named(NamedColor::Foreground),
        bg: Color::Named(NamedColor::Background),
        underline: None,
        looks: Flags::empty(),
    };

    fn of(cell: &Cell) -> Style {
        let looks = LOOKS
            .iter()
            .fold(Flags::empty(), |all, (look, _)| all | *look);
        Style {
            fg: cell.fg,
            bg: cell.bg,
            underline: cell.underline_color(),
            looks: cell.flags & looks,
        }
    }
}

/// The output so far, and the style it leaves the terminal in.
pub struct Drawing {
    out: Vec<u8>,
    style: Style,
}

impl Drawing {
    /// Starts with an empty terminal, whatever it showed before.
    pub fn new() -> Drawing {
        let mut drawing = Drawing {
            out: Vec::new(),
            style: Style::PLAIN,
        };
        // A reset leaves the colors programs changed.
        drawing.text("\x1bc\x1b]104\x1b\\\x1b]110\x1b\\\x1b]111\x1b\\\x1b]112\x1b\\");
        drawing
    }

    pub fn finish(self) -> Vec<u8> {
        self.out
    }

    pub fn colors(&mut self, colors: &Colors) {
        const FOREGROUND: usize = NamedColor::Foreground as usize;
        for index in 0..COUNT {
            let Some(color) = colors[index] else {
                continue;
            };
            let code = match index {
                0..FOREGROUND => format!("4;{index}"),
                // 10, 11 and 12: the text, the background and the cursor.
                _ => (index - FOREGROUND + 10).to_string(),
            };
            let (r, g, b) = (color.r, color.g, color.b);
            self.text(&format!("\x1b]{code};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"));
        }
    }

    /// Goes to an empty second screen.
    pub fn second_screen(&mut self) {
        self.text("\x1b[?1049h");
        // It starts filled with the background color in use, with the cursor where it was.
        self.style(Style::PLAIN);
        self.text("\x1b[2J\x1b[H");
    }

    /// Draws the history and the screen of `grid`, from the top left of an empty screen.
    ///
    /// A bottom row that is marked as wrapped (its other half was scrolled away) is drawn as one
    /// that is not: nothing is left that it could be joined with.
    pub fn rows(&mut self, grid: &Grid<Cell>) {
        let cols = grid.columns();
        let bottom = grid.bottommost_line();
        // Whether the row above wraps into this one.
        let mut continued = false;
        let mut line = grid.topmost_line();
        while line <= bottom {
            let row = &grid[line];
            let last = &row[grid.last_column()];
            let wraps = line < bottom && last.flags.contains(Flags::WRAPLINE);
            // The last column is empty because the wide character after it did not fit.
            let short = wraps && last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
            let end = match (wraps, short) {
                (_, true) => cols - 1,
                // The terminal wraps by itself only when a full row is followed by more.
                (true, false) => cols,
                (false, false) => used(row),
            };
            let mut col = 0;
            while col < end {
                col += self.cell(row, col);
            }
            if continued && end == 0 {
                self.style(Style::PLAIN);
                self.text(" ");
            }
            if short {
                self.leave_last_column_empty(last, &grid[line + 1]);
            } else if !wraps {
                self.style(Style::PLAIN);
                // Wrapping at the bottom fills the new row with the background color in use.
                if continued && end < cols {
                    self.text("\x1b[K");
                }
                if line < bottom {
                    self.text("\r\n");
                }
            }
            continued = wraps;
            line += 1;
        }
    }

    /// Makes the terminal wrap before the last column, `empty`. `next` is the row after it.
    fn leave_last_column_empty(&mut self, empty: &Cell, next: &Row<Cell>) {
        if is_wide(next, 0) && Style::of(&next[Column(0)]) == Style::of(empty) {
            // Drawing `next` does it.
            return;
        }
        // The empty column gets the style of the wide character that did not fit, so one in that
        // style goes first. It has to be erased: writing over it would undo the wrap.
        self.style(Style::of(empty));
        self.text("\u{3000}\r");
        self.style(Style::PLAIN);
        self.text("\x1b[2X");
    }

    /// Draws the cell at `col` and returns how many columns that took.
    fn cell(&mut self, row: &Row<Cell>, col: usize) -> usize {
        let cell = &row[Column(col)];
        let wide = is_wide(row, col);
        self.style(Style::of(cell));
        if cell.c == '\t' || (cell.flags.contains(Flags::WIDE_CHAR) && !wide) {
            // A wide character cut in half is gone, and `Term` keeps tabs in the cells.
            self.text(" ");
        } else {
            self.char(cell.c);
        }
        for mark in cell.zerowidth().into_iter().flatten() {
            self.char(*mark);
        }
        if wide { 2 } else { 1 }
    }

    /// `region` is the first and last row of the last `CSI r`, counted from 1.
    pub fn scroll_region(&mut self, region: Option<(u16, u16)>) {
        if let Some((top, bottom)) = region {
            self.text(&format!("\x1b[{top};{bottom}r"));
        }
    }

    pub fn modes(&mut self, mode: TermMode) {
        for (flag, on) in OFF_AT_FIRST {
            if mode.contains(flag) {
                self.text(on);
            }
        }
        for (flag, off) in ON_AT_FIRST {
            if !mode.contains(flag) {
                self.text(off);
            }
        }
    }

    pub fn cursor_style(&mut self, style: CursorStyle) {
        let steady = match style.shape {
            CursorShape::Block => 2,
            CursorShape::Underline => 4,
            CursorShape::Beam => 6,
            // No program chose a shape; see `NO_SHAPE`.
            CursorShape::HollowBlock | CursorShape::Hidden => {
                if style.blinking {
                    self.text("\x1b[?12h");
                }
                return;
            }
        };
        self.text(&format!("\x1b[{} q", steady - u8::from(style.blinking)));
    }

    /// Puts the cursor of `grid` in its place, with the style it writes in. `first_row` is the row
    /// that positions count from.
    pub fn cursor(&mut self, grid: &Grid<Cell>, first_row: usize) {
        let cursor = &grid.cursor;
        let Point { line, column } = cursor.point;
        let Column(mut col) = column;
        let row = &grid[line];
        // The next character wraps: only a character in the last column leaves the cursor so.
        let wraps_next = cursor.input_needs_wrap && column == grid.last_column();
        if wraps_next && col > 0 && is_wide(row, col - 1) {
            col -= 1;
        }
        let Line(line) = line;
        let line = (line as usize).saturating_sub(first_row);
        self.text(&format!("\x1b[{};{}H", line + 1, col + 1));
        if wraps_next {
            self.cell(row, col);
        }
        self.style(Style::of(&cursor.template));
    }

    fn style(&mut self, style: Style) {
        if style == self.style {
            return;
        }
        self.style = style;
        self.text("\x1b[0");
        for (look, code) in LOOKS {
            if style.looks.contains(look) {
                self.text(&format!(";{code}"));
            }
        }
        self.color(style.fg, 30);
        self.color(style.bg, 40);
        if let Some(color) = style.underline {
            self.color(color, 50);
        }
        self.text("m");
    }

    /// `base` is 30 for the text, 40 for the background and 50 for the underline.
    fn color(&mut self, color: Color, base: usize) {
        let extended = base + 8;
        match color {
            Color::Named(name) => match name as usize {
                index @ 0..8 => self.text(&format!(";{}", base + index)),
                index @ 8..16 => self.text(&format!(";{}", base + 60 + index - 8)),
                // The default color, which the reset at the start of the sequence chose.
                _ => {}
            },
            Color::Indexed(index) => self.text(&format!(";{extended};5;{index}")),
            Color::Spec(rgb) => {
                let (r, g, b) = (rgb.r, rgb.g, rgb.b);
                self.text(&format!(";{extended};2;{r};{g};{b}"));
            }
        }
    }

    fn text(&mut self, text: &str) {
        self.out.extend(text.as_bytes());
    }

    fn char(&mut self, c: char) {
        write!(self.out, "{c}").expect("writing to a Vec does not fail");
    }
}

/// How many columns are left of the blank ones at the end of `row`.
fn used(row: &Row<Cell>) -> usize {
    (0..row.len())
        .rev()
        .find(|col| {
            let cell = &row[Column(*col)];
            !matches!(cell.c, ' ' | '\t')
                || Style::of(cell) != Style::PLAIN
                || cell.zerowidth().is_some_and(|marks| !marks.is_empty())
                || (*col > 0 && is_wide(row, col - 1))
        })
        .map_or(0, |col| col + 1)
}

/// Whether both halves of a wide character are at `col`.
fn is_wide(row: &Row<Cell>, col: usize) -> bool {
    col + 1 < row.len()
        && row[Column(col)].flags.contains(Flags::WIDE_CHAR)
        && row[Column(col + 1)].flags.contains(Flags::WIDE_CHAR_SPACER)
}
