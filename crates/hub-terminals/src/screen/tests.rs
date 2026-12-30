use alacritty_terminal::grid::{Cursor, Dimensions};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::COUNT;

use super::{Rgb, Screen};

fn screen(cols: u16, rows: u16, output: &str) -> Screen {
    let mut screen = Screen::new(cols, rows, 1000);
    screen.feed(output.as_bytes());
    screen
}

fn answers(screen: &mut Screen, output: &str) -> String {
    String::from_utf8(screen.feed(output.as_bytes())).unwrap()
}

fn text(screen: &Screen, line: i32) -> String {
    let row = &screen.term.grid()[Line(line)];
    let text: String = (0..row.len()).map(|col| row[Column(col)].c).collect();
    text.trim_end().to_owned()
}

fn all_text(screen: &Screen) -> String {
    let grid = screen.term.grid();
    let rows = grid.topmost_line().0..=grid.bottommost_line().0;
    let text: String = rows.map(|row| text(screen, row)).collect();
    text.replace(' ', "")
}

fn assert_same(got: &Screen, want: &Screen, when: &str) {
    let (got_grid, want_grid) = (got.term.grid(), want.term.grid());
    let size = |screen: &Screen| {
        let term = &screen.term;
        (term.columns(), term.screen_lines(), term.history_size())
    };
    assert_eq!(size(got), size(want), "size {when}");
    for line in want_grid.topmost_line().0..=want_grid.bottommost_line().0 {
        for col in 0..want_grid.columns() {
            let at = Point::new(Line(line), Column(col));
            assert_eq!(
                visible_parts(&got_grid[at]),
                visible_parts(&want_grid[at]),
                "row {line} column {col} {when}"
            );
        }
    }
    assert_eq!(
        cursor_parts(&got_grid.cursor),
        cursor_parts(&want_grid.cursor),
        "cursor {when}"
    );
    assert_eq!(
        cursor_parts(&got_grid.saved_cursor),
        cursor_parts(&want_grid.saved_cursor),
        "saved cursor {when}"
    );
    assert_eq!(
        got.watch.seen.active_charset, want.watch.seen.active_charset,
        "active character set {when}"
    );
    assert_eq!(got.term.mode(), want.term.mode(), "modes {when}");
    assert_eq!(
        got.term.cursor_style(),
        want.term.cursor_style(),
        "cursor style {when}"
    );
    for index in 0..COUNT {
        assert_eq!(
            got.term.colors()[index],
            want.term.colors()[index],
            "color {index} {when}"
        );
    }
    assert_eq!(
        got.watch.seen.scroll_region, want.watch.seen.scroll_region,
        "scroll region {when}"
    );
}

fn visible_parts(cell: &Cell) -> impl PartialEq + std::fmt::Debug + use<> {
    let c = if cell.c == '\t' { ' ' } else { cell.c };
    let marks = cell.zerowidth().unwrap_or_default().to_vec();
    let colors = (cell.fg, cell.bg, cell.underline_color());
    let link = cell.hyperlink();
    let link = link.map(|link| (link.id().to_owned(), link.uri().to_owned()));
    (c, marks, colors, cell.flags, link)
}

fn cursor_parts(cursor: &Cursor<Cell>) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        (cursor.point.line.0, cursor.point.column.0),
        cursor.input_needs_wrap,
        visible_parts(&cursor.template),
        cursor.charsets,
    )
}

fn copy(screen: &mut Screen) -> Screen {
    let term = &screen.term;
    let mut copy = Screen::new(term.columns() as u16, term.screen_lines() as u16, 1000);
    let answers = copy.feed(&screen.snapshot());
    assert_eq!(answers, b"");
    copy
}

fn assert_copies(screen: &mut Screen, when: &str) -> Screen {
    let copy = copy(screen);
    assert_same(&copy, screen, when);
    copy
}

#[test]
fn the_last_lines_are_kept() {
    let mut screen = Screen::new(80, 24, 10_000);
    let output: String = (1..=100_000).map(|n| format!("\r\nline {n}")).collect();
    for _ in 0..2 {
        screen.feed(output.as_bytes());
        assert_eq!(text(&screen, 23), "line 100000");
        assert_eq!(text(&screen, -10_000), "line 89977");
        assert_eq!(screen.term.grid().history_size(), 10_000);
    }
}

#[test]
fn questions_are_answered() {
    let mut screen = screen(80, 24, "ab");
    assert_eq!(answers(&mut screen, "\x1b[c"), "\x1b[?6c");
    assert_eq!(answers(&mut screen, "\x1b[>c"), "\x1b[>0;2600;1c");
    assert_eq!(answers(&mut screen, "\x1b[5n"), "\x1b[0n");
    assert_eq!(answers(&mut screen, "\x1b[6n"), "\x1b[1;3R");
    assert_eq!(answers(&mut screen, "\x1b[?2004$p"), "\x1b[?2004;2$y");
    assert_eq!(answers(&mut screen, "\x1b[4$p"), "\x1b[4;2$y");
    assert_eq!(
        answers(&mut screen, "\x1b[5nc\x1b[?2004h\x1b[?2004$p\x1b[6n"),
        "\x1b[0n\x1b[?2004;1$y\x1b[1;4R"
    );
}

#[test]
fn colors_are_the_ones_given() {
    let mut screen = Screen::new(80, 24, 0);
    assert_eq!(
        answers(&mut screen, "\x1b]10;?\x07\x1b]11;?\x1b\\"),
        "\x1b]10;rgb:f8f8/f8f8/f2f2\x07\x1b]11;rgb:1b1b/1c1c/1818\x1b\\"
    );

    screen.set_colors(Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 4, g: 5, b: 6 });
    assert_eq!(
        answers(&mut screen, "\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07"),
        "\x1b]10;rgb:0101/0202/0303\x07\x1b]11;rgb:0404/0505/0606\x07\x1b]12;rgb:0101/0202/0303\x07"
    );
    assert_eq!(
        answers(&mut screen, "\x1b]4;1;?;110;?;255;?\x07"),
        "\x1b]4;1;rgb:cccc/0000/0000\x07\x1b]4;110;rgb:8787/afaf/d7d7\x07\x1b]4;255;rgb:eeee/eeee/eeee\x07"
    );

    assert_eq!(
        answers(
            &mut screen,
            "\x1b]4;1;?\x07\x1b]4;1;#102030\x07\x1b]4;1;?\x07\x1b]104;1\x07\x1b]4;1;?\x07"
        ),
        "\x1b]4;1;rgb:cccc/0000/0000\x07\x1b]4;1;rgb:1010/2020/3030\x07\x1b]4;1;rgb:cccc/0000/0000\x07"
    );
    assert_eq!(
        answers(
            &mut screen,
            "\x1b]11;#102030\x07\x1b]12;#405060\x07\x1b]11;?\x07\x1b]12;?\x07"
        ),
        "\x1b]11;rgb:1010/2020/3030\x07\x1b]12;rgb:4040/5050/6060\x07"
    );
}

#[test]
fn the_clipboard_is_never_read() {
    let mut screen = Screen::new(80, 24, 0);
    assert_eq!(
        answers(&mut screen, "\x1b]52;c;?\x07\x1b]52;c;?\x1b\\\x1b[14t"),
        ""
    );
}

#[test]
fn a_snapshot_draws_the_same_screen() {
    let mut output = String::new();
    for n in 0..60 {
        output += &format!("line {n}\tafter a tab\r\n");
    }
    for n in 0..16 {
        let code = if n < 8 { 30 + n } else { 82 + n };
        output += &format!("\x1b[{code}mtext\x1b[0;{}mback\x1b[0m ", code + 10);
    }
    output += "\r\n\x1b[38;5;200;48;5;17m256\x1b[38;2;1;2;3;48;2;4;5;6mtrue\x1b[0m\r\n";
    for style in [
        "1", "2", "3", "4", "4:2", "4:3", "4:4", "4:5", "7", "8", "9", "1;3;4;9",
    ] {
        output += &format!("\x1b[{style}mstyle\x1b[0m ");
    }
    output += "\r\n\x1b[4;58;5;9mred line\x1b[58;2;7;8;9mtrue\x1b[0m e\u{301} \u{4e2d}\u{6587}\r\n";
    output += "\x1b[44m\x1b[K\r\n\x1b[41mpart\x1b[K\x1b[0m\r\nspaces   \x1b[31m   \x1b[0m\r\n";
    output += "\x1b]4;1;#102030\x07\x1b]10;#112233\x07\x1b]11;#445566\x07\x1b]12;#778899\x07";
    output += "\x1b[1;35;46mthe end";
    let mut screen = screen(80, 24, &output);
    assert!(screen.term.history_size() > 40);
    assert_copies(&mut screen, "");

    assert_copies(&mut Screen::new(80, 24, 1000), "unused");
    let mut used = self::screen(
        80,
        24,
        "\x1b]4;3;#010203\x07\x1b[?1049h\x1b[?6h\x1b[42mother",
    );
    used.feed(&screen.snapshot());
    assert_same(&used, &screen, "over another screen");
}

#[test]
fn wrapped_lines_stay_wrapped() {
    let long = "0123456789".repeat(5);
    let wide = "\u{4e2d}\u{6587}".repeat(12);
    let cases = [
        ("a long line", format!("{long}\r\nnext")),
        ("wide characters", format!("{wide}\r\nnext")),
        ("a wide one that does not fit", format!("a{wide}\r\nnext")),
        ("a full row", format!("{}\r\nnext", &long[..20])),
        ("two full rows", format!("{}\r\nnext", &long[..40])),
        (
            "a color where it wraps",
            format!("{}\x1b[41m{long}\x1b[0m", &long[..20]),
        ),
        (
            "a color, scrolled",
            format!("{}\x1b[41m{}", "\r\n".repeat(9), &long[..23]),
        ),
        ("a color with wide ones", format!("a\x1b[45m{wide}\x1b[0m")),
        ("the rest erased", format!("{}\x1b[2K\r\nnext", &long[..25])),
        (
            "the wide one erased",
            format!("a{}\x1b[2K\r\nnext", &wide[..30]),
        ),
        ("many", format!("{long}\r\na{wide}\r\n").repeat(9)),
    ];
    for (when, output) in cases {
        let mut screen = screen(20, 8, &output);
        assert_copies(&mut screen, when);
    }

    let screen = screen(20, 8, &long);
    let last = screen.term.grid()[Line(0)][Column(19)].flags;
    assert!(last.contains(Flags::WRAPLINE));
}

#[test]
fn a_full_screen_program_keeps_what_is_under_it() {
    for before in ["prompt$ ", "\x1b[1;33;44mprompt", "exactly twenty chars"] {
        let mut screen = screen(20, 8, &"history\r\n".repeat(30));
        screen.feed(before.as_bytes());
        screen.feed("\x1b[?1049h\x1b[2;3H\x1b[42mfile \u{4e2d}\u{6587}\x1b[7mstatus".as_bytes());
        let mut untouched = self::screen(20, 8, &"history\r\n".repeat(30));
        untouched.feed(before.as_bytes());
        untouched.feed("\x1b[?1049h\x1b[2;3H\x1b[42mfile \u{4e2d}\u{6587}\x1b[7mstatus".as_bytes());

        let mut copy = assert_copies(&mut screen, before);
        assert!(copy.term.mode().contains(TermMode::ALT_SCREEN));
        assert_same(&screen, &untouched, "after taking the snapshot");

        for screen in [&mut copy, &mut screen, &mut untouched] {
            screen.feed(b"\x1b[?1049l");
        }
        assert_eq!(screen.term.history_size(), 23);
        assert_same(&copy, &untouched, "after the program");
        assert_same(&screen, &untouched, "after the program, in the Hub");
    }
}

#[test]
fn the_scroll_region_goes_along() {
    let more = "\n\nin the region\n\n\n\x1b[Mlast\x1b[2;1H\x1b[L\x1b[8;1H\nbelow";
    for region in ["3;6", ";5", "4", "0;0", "6;3", "2;99"] {
        let output = format!("{}\x1b[{region}r\x1b[5;2H", "line\r\n".repeat(20));
        let mut screen = screen(20, 8, &output);
        let mut copy = assert_copies(&mut screen, region);
        for screen in [&mut screen, &mut copy] {
            screen.feed(more.as_bytes());
        }
        assert_same(&copy, &screen, region);
    }

    for whole in ["\x1bc", "\x1b[?3h", "\x1b[r"] {
        let mut screen = screen(20, 8, "\x1b[3;6r");
        screen.feed(whole.as_bytes());
        let mut copy = assert_copies(&mut screen, whole);
        for screen in [&mut screen, &mut copy] {
            screen.feed(b"\x1b[8;1H\n\nscrolled");
        }
        assert_eq!(screen.term.history_size(), 2);
        assert_same(&copy, &screen, whole);
    }

    let mut screen = screen(20, 8, "\x1b[3;6r");
    screen.resize(20, 9);
    let mut copy = assert_copies(&mut screen, "resized");
    for screen in [&mut screen, &mut copy] {
        screen.feed(b"\x1b[9;1H\n\nscrolled");
    }
    assert_eq!(screen.term.history_size(), 2);
    assert_same(&copy, &screen, "resized");
}

#[test]
fn resizing_to_the_same_size_keeps_the_scroll_region() {
    let mut screen = screen(20, 8, "\x1b[3;6r");
    screen.resize(20, 8);
    assert_eq!(screen.watch.seen.scroll_region, Some((3, 6)));
}

#[test]
fn modes_go_along() {
    let modes = [
        "\x1b[?2004h",
        "\x1b[?1h",
        "\x1b=",
        "\x1b[?1000h",
        "\x1b[?1002h",
        "\x1b[?1003h",
        "\x1b[?1002h\x1b[?1006h",
        "\x1b[?1000h\x1b[?1005h",
        "\x1b[?1004h",
        "\x1b[?25l",
        "\x1b[?12h",
        "\x1b[1 q",
        "\x1b[2 q",
        "\x1b[3 q",
        "\x1b[4 q",
        "\x1b[5 q",
        "\x1b[6 q",
        "\x1b[2;7r\x1b[?6h\x1b[3;4H",
        "\x1b[?6h\x1b[3;4H",
        "\x1b[4h",
        "\x1b[20h",
        "\x1b[?7l",
        "\x1b[?1007l",
        "\x1b[?1042l",
    ];
    let more = "more text that is longer than a row\x1b[1;1Hback\nnext";
    let all = modes.concat();
    for mode in modes.into_iter().chain([all.as_str()]) {
        let mut screen = screen(20, 8, "some text\r\nand more\x1b[1;4H");
        let without = *screen.term.mode();
        screen.feed(mode.as_bytes());
        assert!(*screen.term.mode() != without || mode.ends_with(['q', 'h']));
        let mut copy = assert_copies(&mut screen, mode);
        for screen in [&mut screen, &mut copy] {
            screen.feed(more.as_bytes());
        }
        assert_same(&copy, &screen, mode);
    }
}

#[test]
fn a_cursor_about_to_wrap_goes_along() {
    for row in [
        "exactly twenty chars",
        "\x1b[31mexactly twenty char\x1b[42ms\x1b[1m",
        "eighteen chars 18.\u{4e2d}",
        "\x1b[?7lmore than twenty chars",
        "\x1b[4hexactly twenty chars",
        "exactly twenty char\u{65}\u{301}",
    ] {
        let mut screen = screen(20, 8, row);
        assert!(screen.term.grid().cursor.input_needs_wrap);
        let mut copy = assert_copies(&mut screen, row);
        for screen in [&mut screen, &mut copy] {
            screen.feed("\u{6587}x".as_bytes());
        }
        assert_same(&copy, &screen, row);
    }
}

#[test]
fn a_snapshot_can_be_taken_anywhere() {
    let output = concat!(
        "one\x1b[1;31mred\x1b[0m\r\n",
        "\x1b]0;title\x1b\\after ST\x1b]2;title\x07after BEL",
        "\x1b]4;1;#102030\x1b\\\x1b]10;#405060\x07",
        "\x1bP1$r0m\nq\x1b\\after DCS\x1b_apc\x1b\\",
        "\x1b[3\n1mline feed inside\x1b[3\x18canceled\x1b[3\x1acanceled",
        "\x1b]0;cut \x1b[32moff\x1b[38;2;1;2;3mcolor\x1b[4:3mcurl\x1b[m",
        "\u{4e2d}\u{6587}e\u{301}\u{1f600}\r\n\x1b[2;5r\x1b[4;1H\n\nscrolled",
        "\x1b(0qq\x1b)0\x0ex\x0f\x1b(B\x1b7\x1b]8;id=a;https://example.com\x07link\x1b]8;;\x07\x1b8",
        "\x1b[?2026hsynchronized\x1b[?2026l\x1b[?1049hsecond\x1b[?1049lfirst\x1b[?25l",
    );
    let mut bytes = output.as_bytes().to_vec();
    let cut_off_by_a_character = b"\xe4\xb8\xe6\x96\x87 ";
    let cut_off_by_a_line_feed = b"\xe4\xb8\n.";
    bytes.extend(cut_off_by_a_character);
    bytes.extend(cut_off_by_a_line_feed);

    let mut whole = Screen::new(20, 8, 1000);
    whole.feed(&bytes);
    for cut in 0..=bytes.len() {
        let mut screen = Screen::new(20, 8, 1000);
        screen.feed(&bytes[..cut]);
        let mut copy = copy(&mut screen);
        for screen in [&mut screen, &mut copy] {
            screen.feed(&bytes[cut..]);
        }
        let when = format!("cut at {cut}");
        assert_same(&copy, &whole, &when);
        assert_same(&screen, &whole, &when);
    }
}

#[test]
fn an_endless_sequence_is_not_kept_whole() {
    let mut screen = screen(20, 8, "text\x1b]0;");
    screen.feed(&vec![b'x'; 2 * super::MAX_UNFINISHED_BYTES]);
    assert_eq!(screen.watch.unfinished.len(), super::MAX_UNFINISHED_BYTES);
    let mut copy = copy(&mut screen);
    for screen in [&mut screen, &mut copy] {
        screen.feed(b"xxx\x07 more");
    }
    assert_same(&copy, &screen, "after its end");
}

#[test]
fn resizing_reflows() {
    let line = "\u{4e2d}\u{6587}\u{6298}\u{884c} and \x1b[32mEnglish\x1b[0m, ".repeat(12);
    let output = format!("{line}\r\nshort\r\na{line}\r\n").repeat(12) + "$ \u{8f38}\u{5165}";
    let mut screen = screen(100, 24, &output);
    for cols in [60, 100, 45, 120] {
        screen.resize(cols, 24);
        let cursor = screen.term.grid().cursor.point;
        assert!((0..24).contains(&cursor.line.0) && cursor.column.0 < usize::from(cols));
        assert_copies(&mut screen, &format!("{cols} columns"));
    }
}

#[test]
fn a_cursor_about_to_wrap_on_the_second_screen_can_be_resized() {
    let mut screen = screen(120, 24, "\x1b[?1049h\x1b[H");
    screen.feed("x".repeat(120).as_bytes());
    screen.resize(130, 20);
    assert_copies(&mut screen, "the second screen");
    screen.feed(b"y\x1b[?1049l");
    assert_copies(&mut screen, "back on the first screen");
}

#[test]
fn a_color_that_is_too_long_does_no_harm() {
    let color = "0".repeat(60);
    let screen = screen(20, 8, &format!("\x1b]4;1;#{color}\x07text"));
    assert_eq!(text(&screen, 0), "text");
}

fn assert_goes_on_the_same(screen: &mut Screen, more: &str, when: &str) {
    let mut copy = assert_copies(screen, when);
    for screen in [&mut *screen, &mut copy] {
        screen.feed(more.as_bytes());
    }
    assert_same(&copy, screen, &format!("{when}, then {more:?}"));
}

#[test]
fn the_saved_cursor_goes_along() {
    for before in [
        "ab\x1b7\r\n\r\nstatus",
        "ab\x1b[1;31;44m\x1b(0\x1b[s\x1b[m\x1b(B\r\nstatus",
        "exactly twenty chars\x1b7 and more of it",
        "eighteen chars 18.\u{4e2d}\x1b7\u{6587} and more of it",
        "exactly twenty chars\x1b7\x1b[2;4r\x1b[?6hin the region",
        "\x1b[?1049h\x1b[3;5H\x1b[32m\x1b7\x1b[7;1Hstatus",
        "ab\x1b7\r\n\x1b[?1049h\x1b[3;5H\x1b7\x1b[7;1Hstatus",
        "\x1b[?1049h\x1b[3;5H\x1b[32m\x1b7\x1b[?1049lab\x1b7\r\nstatus",
    ] {
        for more in [
            "\x1b8cd",
            "\x1b[?1049l\x1b8cd",
            "\x1b[?1049h\x1b8cd\x1b[?1049l\x1b8ef",
        ] {
            assert_goes_on_the_same(&mut screen(20, 8, before), more, before);
        }
    }

    let history = "history\r\n".repeat(30) + "ab\x1b7\r\nstatus";
    let snapshot = String::from_utf8(screen(20, 8, &history).snapshot()).unwrap();
    assert!(snapshot.find("\x1b7") > snapshot.find("status"));

    let mut kept = screen(20, 8, "ab\x1b7\r\n\r\nstatus");
    kept.snapshot();
    kept.feed(b"\x1b8cd");
    assert_eq!(text(&kept, 0), "abcd");
}

#[test]
fn a_saved_cursor_about_to_wrap_can_be_resized() {
    let mut screen = screen(20, 8, "exactly twenty chars\x1b7\r\nnext");
    screen.resize(30, 8);
    assert_goes_on_the_same(&mut screen, "\x1b8x", "wider");
    assert_eq!(text(&screen, 0), "exactly twenty charsx");
}

#[test]
fn a_cursor_outside_the_scroll_region_stays_there_in_origin_mode() {
    for before in [
        "ab\x1b7\x1b[4;6r\x1b[?6h\x1b8",
        "ab\x1b7\x1b[4;6r\x1b[?6h\x1b8\ncd",
        "\x1b[2;3H\x1b7\x1b[4;6r\x1b[?6h\x1b8\x1bM",
        "\x1b[8;3H\x1b[31m\x1b7\x1b[4;6r\x1b[?6h\x1b8\x1bM",
        "exactly twenty chars\x1b7\x1b[4;6r\x1b[?6h\x1b8",
    ] {
        let mut screen = screen(20, 8, before);
        let line = screen.term.grid().cursor.point.line.0;
        assert!(!(3..6).contains(&line), "row {line} {before}");
        assert_goes_on_the_same(&mut screen, "x", before);
    }
}

#[test]
fn the_character_sets_go_along() {
    for (before, more) in [
        ("\x1b(0lqqk\r\nx", "  x\r\nmqqj"),
        ("\x1b)0ab\x0eqq", "x\x0fx"),
        ("\x1b)0\x0eqq\x0f", "x\x0ex"),
        ("\x1b(0\x1b)B\x0eqq", "x\x0fx"),
        ("\x1b*0\x1b+0ab", "x"),
        ("\x1b(0\x1b[?1049hqq", "x\x1b[?1049lx"),
        ("\x1b[?1049h\x1b(0qq\x1b)0\x0e", "x\x1b[?1049lx"),
        ("\x1b(0qqqqqqqqqqqqqqqqqqqq", "x"),
        ("\x1b)0\x0eqq\x1bcab", "x"),
    ] {
        assert_goes_on_the_same(&mut screen(20, 8, before), more, before);
    }

    let mut screen = screen(20, 8, "\x1b(0lqqk\r\nx");
    let mut copy = copy(&mut screen);
    copy.feed(b"  x");
    assert_eq!(text(&copy, 0), "\u{250c}\u{2500}\u{2500}\u{2510}");
    assert_eq!(text(&copy, 1), "\u{2502}  \u{2502}");
}

#[test]
fn links_go_along() {
    let wide = "\u{4e2d}\u{6587}".repeat(8);
    for before in [
        "\x1b]8;id=one;https://example.com/a;b?c=d\x07link\x1b]8;;\x07 text",
        "\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ text",
        "\x1b]8;;https://example.com\x07a link that wraps to the next row\x1b]8;;\x07 text",
        "\x1b]8;;https://example.com\x07two\r\nrows  \x1b]8;;\x07\r\ntext",
        "\x1b]8;;https://a.example\x07a\x1b]8;;https://b.example\x07b\x1b[31mred\x1b]8;;\x07red",
        "\x1b]8;;https://example.com\x07in the \x1b[1mmiddle",
        "\x1b]8;;https://example.com\x07exactly twenty chars",
        "\x1b]8;;https://example.com\x07\x1b7\x1b]8;;\x07\r\ntext",
        &format!("a\x1b]8;;https://example.com\x07{wide}\x1b]8;;\x07"),
        &format!("a{}\x1b]8;;https://example.com\x07{wide}", &wide[..27]),
    ] {
        for more in ["more", "\x1b]8;;\x07more", "\x1b8more"] {
            assert_goes_on_the_same(&mut screen(20, 8, before), more, before);
        }
    }

    let mut screen = screen(20, 8, "\x1b]8;;https://example.com\x07link");
    let copy = copy(&mut screen);
    let link = copy.term.grid()[Line(0)][Column(0)].hyperlink().unwrap();
    assert_eq!(link.uri(), "https://example.com");
}

#[test]
fn a_long_prompt_survives_narrowing() {
    let wide = "\u{4e2d}\u{6587}".repeat(15);
    let prompts = [
        format!("{}$ ", "p".repeat(58)),
        "p".repeat(45),
        format!("{}$ ", "p".repeat(43)),
        format!("{}$ ", "p".repeat(44)),
        "p".repeat(90),
        format!("{wide}$ "),
        format!("a{wide}$ "),
    ];
    let befores = [
        String::new(),
        "one\r\ntwo\r\n".into(),
        "line\r\n".repeat(23),
        "line\r\n".repeat(60),
        "line\r\n".repeat(60) + "\x1b[H\x1b[2J",
        format!("{}\r\n", "long ".repeat(30)).repeat(20),
        format!("{}\r\n", "long ".repeat(30)).repeat(20) + "\x1b[H\x1b[2J",
    ];
    for prompt in &prompts {
        for before in &befores {
            for second_screen in [false, true] {
                for narrow in [(45, 24), (30, 24), (45, 40), (45, 12)] {
                    let when = format!("{prompt:?} after {before:?} at {narrow:?}");
                    let mut resized = screen(100, 24, &(before.clone() + prompt));
                    let mut untouched = screen(100, 24, &(before.clone() + prompt));
                    if second_screen {
                        resized.feed(b"\x1b[?1049h\x1b[5;5Heditor");
                    }
                    for _ in 0..2 {
                        resized.resize(narrow.0, narrow.1);
                        resized.resize(100, 24);
                    }
                    if second_screen {
                        assert_eq!(text(&resized, 4), "    editor");
                        resized.feed(b"\x1b[?1049l");
                        untouched.feed(b"\x1b[?1049h\x1b[?1049l");
                    }
                    assert_same(&resized, &untouched, &when);
                    for screen in [&mut resized, &mut untouched] {
                        screen.feed(b"typed");
                    }
                    assert_same(&resized, &untouched, &when);
                }
            }
        }
    }
}

#[test]
fn a_cursor_moved_back_into_a_long_line_survives_narrowing() {
    let command = "$ cargo test --workspace --all-features -- --nocapture some_name";
    let progress = format!("{}100%", "#".repeat(90));
    let wide = "\u{4e2d}\u{6587}".repeat(20);
    for line in [command, &progress, &wide] {
        for before in ["", "\x1b[H\x1b[2J", "one\r\n"] {
            for history in [0, 5, 60] {
                for moved in ["\r", "\r\x1b[2C", "\x1b[30D", "\r\nbelow\x1b[A\r\x1b[4C"] {
                    let output = "line\r\n".repeat(history) + before + line + moved;
                    let mut resized = screen(100, 24, &output);
                    let mut untouched = screen(100, 24, &output);
                    for _ in 0..2 {
                        resized.resize(45, 24);
                        assert_eq!(all_text(&resized), all_text(&untouched), "{output:?}");
                        resized.resize(100, 24);
                    }
                    assert_eq!(all_text(&resized), all_text(&untouched), "{output:?}");
                    for screen in [&mut resized, &mut untouched] {
                        screen.feed(b"TYPED");
                    }
                    assert_eq!(all_text(&resized), all_text(&untouched), "{output:?}");
                }
            }
        }
    }
}

#[test]
fn a_line_longer_than_the_screen_keeps_its_text() {
    let line: String = ('a'..='z').cycle().take(400).collect();
    let mut screen = screen(100, 8, &(line.clone() + "\r"));
    screen.resize(20, 8);
    assert_eq!(all_text(&screen), line);
}

#[test]
fn a_long_prompt_stays_on_the_screen_when_there_is_room() {
    let mut screen = screen(100, 24, &"p".repeat(60));
    screen.resize(45, 24);
    assert_eq!(screen.term.history_size(), 0);
    assert_eq!(text(&screen, 1), "p".repeat(15));
    assert_eq!(answers(&mut screen, "\x1b[6n"), "\x1b[2;16R");
}
