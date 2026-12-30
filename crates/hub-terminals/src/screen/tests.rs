use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};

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

    // Each answer is the color at that point of the output.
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
