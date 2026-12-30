use std::io::Write as _;
use std::ops::Range;

use alacritty_terminal::grid::{Charsets, Cursor, Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::color::{COUNT, Colors};
use alacritty_terminal::vte::ansi::{
    CharsetIndex, Color, CursorShape, CursorStyle, NamedColor, StandardCharset,
};

const SGR_OF_LOOKS: [(Flags, &str); 11] = [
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

const TURN_ON_AFTER_RESET: [(TermMode, &str); 12] = [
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

const TURN_OFF_AFTER_RESET: [(TermMode, &str); 4] = [
    (TermMode::LINE_WRAP, "\x1b[?7l"),
    (TermMode::SHOW_CURSOR, "\x1b[?25l"),
    (TermMode::ALTERNATE_SCROLL, "\x1b[?1007l"),
    (TermMode::URGENCY_HINTS, "\x1b[?1042l"),
];

const CHARSETS: [(CharsetIndex, char); 4] = [
    (CharsetIndex::G0, '('),
    (CharsetIndex::G1, ')'),
    (CharsetIndex::G2, '*'),
    (CharsetIndex::G3, '+'),
];

#[derive(Clone, PartialEq)]
struct Style {
    fg: Color,
    bg: Color,
    underline: Option<Color>,
    looks: Flags,
    link: Option<Hyperlink>,
}

impl Style {
    const PLAIN: Style = Style {
        fg: Color::Named(NamedColor::Foreground),
        bg: Color::Named(NamedColor::Background),
        underline: None,
        looks: Flags::empty(),
        link: None,
    };

    fn of(cell: &Cell) -> Style {
        let looks = SGR_OF_LOOKS
            .iter()
            .fold(Flags::empty(), |all, (look, _)| all | *look);
        Style {
            fg: cell.fg,
            bg: cell.bg,
            underline: cell.underline_color(),
            looks: cell.flags & looks,
            link: cell.hyperlink(),
        }
    }
}

pub struct Drawing {
    out: Vec<u8>,
    style: Style,
    charsets: Charsets,
    active_charset: CharsetIndex,
    active_charset_at_the_end: CharsetIndex,
}

impl Drawing {
    pub fn new(active_charset_at_the_end: CharsetIndex) -> Drawing {
        let mut drawing = Drawing {
            out: Vec::new(),
            style: Style::PLAIN,
            charsets: Charsets::default(),
            active_charset: CharsetIndex::G0,
            active_charset_at_the_end,
        };
        // `ESC c` leaves the colors that programs changed.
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
                _ => (index - FOREGROUND + 10).to_string(),
            };
            let (r, g, b) = (color.r, color.g, color.b);
            self.text(&format!("\x1b]{code};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"));
        }
    }

    pub fn enter_second_screen(&mut self) {
        // `CSI ? 1049 h` fills the screen with the background in use and leaves the cursor in place.
        self.text("\x1b[?1049h");
        self.write_plainly();
        self.text("\x1b[2J\x1b[H");
    }

    pub fn leave_second_screen(&mut self) {
        self.text("\x1b[?1049l");
    }

    // xterm.js counts the saved row from the top of the history, which has to be drawn before.
    pub fn save_cursor(&mut self, grid: &Grid<Cell>) {
        let saved = &grid.saved_cursor;
        if *saved == Cursor::default() {
            return;
        }
        self.go_to_column_of(grid, saved);
        self.continue_like(grid, saved);
        self.text("\x1b7");
        self.write_plainly();
        let line = saved.point.line;
        if waits_to_wrap(grid, saved) && wraps(grid, line) {
            self.cell(&grid[line + 1], 0);
            self.write_plainly();
        }
    }

    pub fn rows(&mut self, grid: &Grid<Cell>) {
        let cols = grid.columns();
        let bottom = grid.bottommost_line();
        let mut continues_row_above = false;
        let mut line = grid.topmost_line();
        while line <= bottom {
            let row = &grid[line];
            let last = &row[grid.last_column()];
            let wraps = wraps(grid, line);
            let leaves_last_column_empty =
                wraps && last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
            let end = match (wraps, leaves_last_column_empty) {
                (_, true) => cols - 1,
                // A terminal wraps only when a full row is followed by more.
                (true, false) => cols,
                (false, false) => length_without_trailing_blanks(row),
            };
            let mut col = 0;
            while col < end {
                col += self.cell(row, col);
            }
            if continues_row_above && end == 0 {
                self.style(Style::PLAIN);
                self.text(" ");
            }
            if leaves_last_column_empty {
                self.wrap_before_last_column(last, &grid[line + 1]);
            } else if !wraps {
                self.style(Style::PLAIN);
                // Wrapping at the bottom fills the new row with the background in use.
                if continues_row_above && end < cols {
                    self.text("\x1b[K");
                }
                if line < bottom {
                    self.text("\r\n");
                }
            }
            continues_row_above = wraps;
            line += 1;
        }
    }

    fn wrap_before_last_column(&mut self, empty: &Cell, next: &Row<Cell>) {
        if has_whole_wide_character(next, 0) && Style::of(&next[Column(0)]) == Style::of(empty) {
            return;
        }
        // Writing over the wide character, unlike erasing it, makes `Term` forget the wrap before it.
        self.style(Style::of(empty));
        self.text("\u{3000}\r");
        self.style(Style::PLAIN);
        self.text("\x1b[2X");
    }

    fn cell(&mut self, row: &Row<Cell>, col: usize) -> usize {
        let cell = &row[Column(col)];
        let wide = has_whole_wide_character(row, col);
        self.style(Style::of(cell));
        // `Term` keeps tabs in the cells.
        if cell.c == '\t' || (cell.flags.contains(Flags::WIDE_CHAR) && !wide) {
            self.text(" ");
        } else {
            self.char(cell.c);
        }
        for mark in cell.zerowidth().into_iter().flatten() {
            self.char(*mark);
        }
        if wide { 2 } else { 1 }
    }

    pub fn scroll_region(&mut self, region: Option<(u16, u16)>) {
        if let Some((top, bottom)) = region {
            self.text(&format!("\x1b[{top};{bottom}r"));
        }
    }

    pub fn modes(&mut self, mode: TermMode) {
        for (flag, on) in TURN_ON_AFTER_RESET {
            if mode.contains(flag) {
                self.text(on);
            }
        }
        for (flag, off) in TURN_OFF_AFTER_RESET {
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
            CursorShape::HollowBlock | CursorShape::Hidden => {
                if style.blinking {
                    self.text("\x1b[?12h");
                }
                return;
            }
        };
        self.text(&format!("\x1b[{} q", steady - u8::from(style.blinking)));
    }

    pub fn cursor(&mut self, grid: &Grid<Cell>) {
        self.go_to_column_of(grid, &grid.cursor);
        self.continue_like(grid, &grid.cursor);
    }

    pub fn cursor_in_origin_mode(&mut self, grid: &Grid<Cell>, kept_in: Range<usize>) {
        let line = grid.cursor.point.line.0 as usize;
        let saved_line = grid.saved_cursor.point.line.0 as usize;
        let both_above = line < kept_in.start && saved_line < kept_in.start;
        let both_below = line >= kept_in.end && saved_line >= kept_in.end;
        let col = column_to_continue_from(grid, &grid.cursor);
        if both_above || both_below {
            // In origin mode `Term` leaves the scroll region only on `ESC 8`; xterm.js never does.
            self.go_from_saved_cursor(&grid.saved_cursor, line, col);
        } else {
            self.go_to(line.saturating_sub(kept_in.start), col);
        }
        self.continue_like(grid, &grid.cursor);
    }

    fn go_from_saved_cursor(&mut self, saved: &Cursor<Cell>, line: usize, col: usize) {
        self.text("\x1b8");
        self.style = Style::of(&saved.template);
        self.charsets = saved.charsets;
        let saved_line = saved.point.line.0 as usize;
        self.text(&"\n".repeat(line.saturating_sub(saved_line)));
        self.text(&"\x1bM".repeat(saved_line.saturating_sub(line)));
        self.text("\r");
        if col > 0 {
            self.text(&format!("\x1b[{col}C"));
        }
    }

    fn go_to(&mut self, line: usize, col: usize) {
        self.text(&format!("\x1b[{};{}H", line + 1, col + 1));
    }

    fn go_to_column_of(&mut self, grid: &Grid<Cell>, cursor: &Cursor<Cell>) {
        let Line(line) = cursor.point.line;
        self.go_to(line as usize, column_to_continue_from(grid, cursor));
    }

    fn continue_like(&mut self, grid: &Grid<Cell>, cursor: &Cursor<Cell>) {
        if waits_to_wrap(grid, cursor) {
            self.write_plainly();
            self.cell(
                &grid[cursor.point.line],
                column_to_continue_from(grid, cursor),
            );
        }
        self.write_like(cursor);
    }

    fn write_plainly(&mut self) {
        self.style(Style::PLAIN);
        self.charsets(Charsets::default(), CharsetIndex::G0);
    }

    fn write_like(&mut self, cursor: &Cursor<Cell>) {
        self.style(Style::of(&cursor.template));
        self.charsets(cursor.charsets, self.active_charset_at_the_end);
    }

    fn charsets(&mut self, charsets: Charsets, active: CharsetIndex) {
        for (index, designator) in CHARSETS {
            if charsets[index] != self.charsets[index] {
                let charset = match charsets[index] {
                    StandardCharset::Ascii => 'B',
                    StandardCharset::SpecialCharacterAndLineDrawing => '0',
                };
                self.text(&format!("\x1b{designator}{charset}"));
            }
        }
        self.charsets = charsets;
        if active != self.active_charset {
            self.text(if active == CharsetIndex::G1 {
                "\x0e"
            } else {
                "\x0f"
            });
        }
        self.active_charset = active;
    }

    fn style(&mut self, style: Style) {
        if style == self.style {
            return;
        }
        let before = std::mem::replace(&mut self.style, style.clone());
        if style.link != before.link {
            self.link(style.link.as_ref());
            if style
                == (Style {
                    link: style.link.clone(),
                    ..before
                })
            {
                return;
            }
        }
        self.text("\x1b[0");
        for (look, code) in SGR_OF_LOOKS {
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

    fn link(&mut self, link: Option<&Hyperlink>) {
        match link {
            Some(link) => self.text(&format!("\x1b]8;id={};{}\x1b\\", link.id(), link.uri())),
            None => self.text("\x1b]8;;\x1b\\"),
        }
    }

    fn color(&mut self, color: Color, first_color_code: usize) {
        let extended = first_color_code + 8;
        match color {
            Color::Named(name) => match name as usize {
                index @ 0..8 => self.text(&format!(";{}", first_color_code + index)),
                index @ 8..16 => self.text(&format!(";{}", first_color_code + 60 + index - 8)),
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

fn waits_to_wrap(grid: &Grid<Cell>, cursor: &Cursor<Cell>) -> bool {
    cursor.input_needs_wrap && cursor.point.column == grid.last_column()
}

fn wraps(grid: &Grid<Cell>, line: Line) -> bool {
    let last = &grid[line][grid.last_column()];
    line < grid.bottommost_line() && last.flags.contains(Flags::WRAPLINE)
}

fn column_to_continue_from(grid: &Grid<Cell>, cursor: &Cursor<Cell>) -> usize {
    let Point { line, column } = cursor.point;
    let Column(col) = column;
    if waits_to_wrap(grid, cursor) && col > 0 && has_whole_wide_character(&grid[line], col - 1) {
        return col - 1;
    }
    col
}

fn length_without_trailing_blanks(row: &Row<Cell>) -> usize {
    (0..row.len())
        .rev()
        .find(|col| {
            let cell = &row[Column(*col)];
            !matches!(cell.c, ' ' | '\t')
                || Style::of(cell) != Style::PLAIN
                || cell.zerowidth().is_some_and(|marks| !marks.is_empty())
                || (*col > 0 && has_whole_wide_character(row, col - 1))
        })
        .map_or(0, |col| col + 1)
}

fn has_whole_wide_character(row: &Row<Cell>, col: usize) -> bool {
    col + 1 < row.len()
        && row[Column(col)].flags.contains(Flags::WIDE_CHAR)
        && row[Column(col + 1)].flags.contains(Flags::WIDE_CHAR_SPACER)
}
