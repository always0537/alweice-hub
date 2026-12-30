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
            set_columns(grid, cols);
            set_rows(grid, rows);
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

// `Grid` loses the cursor when it joins the cursor's row with rows that are in the history.
fn set_columns_below_history(grid: &mut Grid<Cell>, cols: usize) {
    let rows = grid.screen_lines();
    let added = rows_in_history_that_wrap_into_the_screen(grid);
    set_rows(grid, rows + added);
    let empty_before = empty_rows_at_bottom(grid);
    set_columns(grid, cols);
    let empty_added = empty_rows_at_bottom(grid).saturating_sub(empty_before);
    let line = grid.cursor.point.line.0 as usize;
    move_to_history(grid, added.saturating_sub(empty_added).min(line));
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

// `Grid` miscounts the cursor's column where a wide character did not fit in a row.
fn set_columns(grid: &mut Grid<Cell>, cols: usize) {
    let cursor = &grid.cursor;
    let mut marked = cursor.point;
    let at_row_start = marked.column == 0 && !cursor.input_needs_wrap;
    if !at_row_start && !cursor.input_needs_wrap {
        marked.column -= 1;
    }
    let mark = Hyperlink::new(Some("alweice-hub-cursor"), String::new());
    let original = grid[marked].clone();
    grid[marked].set_hyperlink(Some(mark.clone()));
    // `Grid` drops blank cells at the end of a row that it splits.
    grid[marked].c = 'x';

    grid.resize::<Color>(true, grid.screen_lines(), cols);

    let Some(marked) = find_link(grid, &mark) else {
        return;
    };
    grid[marked].set_hyperlink(original.hyperlink());
    grid[marked].c = original.c;
    grid.cursor.point = marked;
    grid.cursor.input_needs_wrap = false;
    if at_row_start {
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

fn find_link(grid: &Grid<Cell>, link: &Hyperlink) -> Option<Point> {
    (0..grid.screen_lines() as i32)
        .flat_map(|line| (0..grid.columns()).map(move |col| Point::new(Line(line), Column(col))))
        .find(|point| grid[*point].hyperlink().as_ref() == Some(link))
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
