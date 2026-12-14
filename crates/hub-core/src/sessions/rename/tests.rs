use super::{MAX_GRAPHEMES, graphemes, normalize};

#[test]
fn normalize_turns_line_breaks_into_spaces() {
    assert_eq!(normalize("a\r\nb"), "a b");
    for raw in [
        "a\rb",
        "a\nb",
        "a\u{0B}b",
        "a\u{0C}b",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{2029}b",
    ] {
        assert_eq!(normalize(raw), "a b", "{raw:?}");
    }
    assert_eq!(normalize("a\n\nb"), "a  b");
}

#[test]
fn normalize_turns_control_characters_into_spaces() {
    for raw in ["a\tb", "a\u{07}b", "a\u{1B}b"] {
        assert_eq!(normalize(raw), "a b", "{raw:?}");
    }
}

#[test]
fn normalize_trims_unicode_white_space() {
    assert_eq!(normalize("  x \u{3000}"), "x");
    assert_eq!(normalize("\u{A0}x\n"), "x");
    assert_eq!(normalize("a  b"), "a  b");
    assert_eq!(normalize("\u{FEFF}x"), "\u{FEFF}x");
}

#[test]
fn names_are_counted_in_graphemes() {
    assert_eq!(graphemes("👨‍👩‍👧"), 1);
    assert_eq!(graphemes("e\u{301}"), 1);
    assert_eq!(graphemes("中"), 1);
    assert!(graphemes(&"中".repeat(200)) <= MAX_GRAPHEMES);
    assert!(graphemes(&"中".repeat(201)) > MAX_GRAPHEMES);
    assert!(graphemes(&"👨‍👩‍👧".repeat(200)) <= MAX_GRAPHEMES);
}
