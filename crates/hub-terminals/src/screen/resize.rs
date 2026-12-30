use alacritty_terminal::grid::{Cursor, Dimensions, Grid, GridCell};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::Color;

pub fn first_screen(grid: &mut Grid<Cell>, rows: usize, cols: usize) {
    let never_saved = grid.saved_cursor == Cursor::default();
    set_rows_like_xterm_js(grid, rows);
    if cols != grid.columns() {
        let saved_line = grid.saved_cursor.point.line;
        if grid.history_size() == 0 {
            set_rows(grid, rows - empty_rows_at_bottom(grid));
            set_columns(grid, cols, rows);
        } else {
            set_columns_below_history(grid, cols);
        }
        grid.saved_cursor.point.line = saved_line;
    }
    if never_saved {
        grid.saved_cursor = Cursor::default();
    }
    let_waiting_cursors_continue(grid);
}

pub fn second_screen(grid: &mut Grid<Cell>, rows: usize, cols: usize) {
    grid.resize::<Color>(false, rows, cols);
    let_waiting_cursors_continue(grid);
}

fn set_rows(grid: &mut Grid<Cell>, rows: usize) {
    grid.resize::<Color>(true, rows, grid.columns());
}

// xterm.js brings back history only when nothing is empty below; `Grid` always does.
fn set_rows_like_xterm_js(grid: &mut Grid<Cell>, rows: usize) {
    let added = rows.saturating_sub(grid.screen_lines());
    let brought_back = if empty_rows_at_bottom(grid) > 0 {
        added.min(grid.history_size())
    } else {
        0
    };
    set_rows(grid, rows);
    move_to_history(grid, brought_back);
}

fn move_to_history(grid: &mut Grid<Cell>, count: usize) {
    let style = std::mem::take(&mut grid.cursor.template);
    let whole_screen = Line(0)..Line(grid.screen_lines() as i32);
    grid.scroll_up::<Color>(&whole_screen, count);
    grid.cursor.template = style;
    for cursor in [&mut grid.cursor, &mut grid.saved_cursor] {
        cursor.point.line = (cursor.point.line - count).max(Line(0));
    }
}

// `Grid` cannot join rows on the screen with rows in the history without misplacing the cursor.
fn set_columns_below_history(grid: &mut Grid<Cell>, cols: usize) {
    let rows = grid.screen_lines();
    let added = rows_in_history_that_wrap_into_the_screen(grid);
    set_rows(grid, rows + added);
    let empty_before = empty_rows_at_bottom(grid);
    set_columns(grid, cols, rows + added);
    let empty = empty_rows_at_bottom(grid);
    let line = grid.cursor.point.line.0 as usize;
    let to_history = added
        .saturating_sub(empty.saturating_sub(empty_before))
        .min(line)
        .max(added.saturating_sub(empty));
    move_to_history(grid, to_history);
    set_rows(grid, rows);
}

fn rows_in_history_that_wrap_into_the_screen(grid: &Grid<Cell>) -> usize {
    (1..=grid.history_size())
        .take_while(|above| wraps(grid, Line(-(*above as i32))))
        .count()
}

fn wraps(grid: &Grid<Cell>, line: Line) -> bool {
    grid[line][grid.last_column()]
        .flags
        .contains(Flags::WRAPLINE)
}

fn empty_rows_at_bottom(grid: &Grid<Cell>) -> usize {
    let below_cursor = grid.cursor.point.line.0 + 1..grid.screen_lines() as i32;
    below_cursor
        .rev()
        .take_while(|line| {
            let row = &grid[Line(*line)];
            (0..grid.columns()).all(|col| row[Column(col)].is_empty())
        })
        .count()
}

// `Grid` miscounts the cursor's column where a wide character did not fit in a row, and drops rows
// below the cursor when it joins the cursor's row.
fn set_columns(grid: &mut Grid<Cell>, cols: usize, rows_after: usize) {
    let mark = CursorMark::put(grid);
    grid.cursor.point = Point::new(grid.bottommost_line(), Column(0));
    grid.cursor.input_needs_wrap = false;
    grid.resize::<Color>(true, grid.screen_lines(), cols);
    set_rows(grid, rows_after);
    mark.take_back(grid);
}

struct CursorMark {
    link: Hyperlink,
    original: Cell,
    before_cursor: bool,
}

impl CursorMark {
    fn put(grid: &mut Grid<Cell>) -> CursorMark {
        let cursor = &grid.cursor;
        let mut point = cursor.point;
        let before_cursor = cursor.input_needs_wrap || point.column > 0;
        if before_cursor && !cursor.input_needs_wrap {
            point.column -= 1;
        }
        let mark = CursorMark {
            link: Hyperlink::new(Some("alweice-hub-cursor"), String::new()),
            original: grid[point].clone(),
            before_cursor,
        };
        grid[point].set_hyperlink(Some(mark.link.clone()));
        // `Grid` drops blank cells at the end of a row that it splits.
        grid[point].c = 'x';
        mark
    }

    fn take_back(self, grid: &mut Grid<Cell>) {
        grid.cursor.point = Point::default();
        let Some(mut marked) = self.find(grid) else {
            return;
        };
        grid[marked].set_hyperlink(self.original.hyperlink());
        grid[marked].c = self.original.c;

        let rows_above_screen = (-marked.line.0).max(0) as usize;
        marked.line += bring_back_over_empty_rows(grid, rows_above_screen);
        if marked.line < 0 {
            return;
        }
        grid.cursor.point = marked;
        if !self.before_cursor {
            return;
        }
        if marked.column < grid.last_column() {
            grid.cursor.point.column += 1;
        } else if marked.line < grid.bottommost_line() && wraps(grid, marked.line) {
            grid.cursor.point = Point::new(marked.line + 1, Column(0));
        } else {
            grid.cursor.input_needs_wrap = true;
        }
    }

    fn find(&self, grid: &Grid<Cell>) -> Option<Point> {
        (grid.topmost_line().0..=grid.bottommost_line().0)
            .rev()
            .flat_map(|line| (0..grid.columns()).map(move |col| (line, col)))
            .map(|(line, col)| Point::new(Line(line), Column(col)))
            .find(|point| grid[*point].hyperlink().as_ref() == Some(&self.link))
    }
}

fn bring_back_over_empty_rows(grid: &mut Grid<Cell>, wanted: usize) -> usize {
    let rows = grid.screen_lines();
    let count = wanted.min(empty_rows_at_bottom(grid));
    set_rows(grid, rows + count);
    set_rows(grid, rows);
    count
}

// `Grid` leaves a cursor that waited to wrap inside a row that got wider without being joined.
fn let_waiting_cursors_continue(grid: &mut Grid<Cell>) {
    let last_column = grid.last_column();
    for cursor in [&mut grid.cursor, &mut grid.saved_cursor] {
        if cursor.input_needs_wrap && cursor.point.column < last_column {
            cursor.input_needs_wrap = false;
            cursor.point.column += 1;
        }
    }
}
