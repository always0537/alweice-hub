use super::{MESSAGE_CHARS, mask, mask_within};

#[test]
fn mask_rules() {
    assert_eq!(
        mask("\u{1b}[31mError\u{1b}[0m:\n  bad \t thing\r\n"),
        "Error: bad thing"
    );
    assert_eq!(mask("\u{1b}]0;title\u{7}done"), "done");
    assert_eq!(mask("a\u{0}b\u{7f}c"), "abc");
    assert_eq!(
        mask("proxy http://user:pw@localhost:8080/x failed"),
        "proxy http://[redacted]@localhost:8080/x failed"
    );
    assert_eq!(mask("see https://user:pw@example.com/x"), "see [email]");
    assert_eq!(mask("mail a.b@example.com, now"), "mail [email] now");
    assert_eq!(mask("x@y is not one"), "x@y is not one");
    assert_eq!(
        mask("token sk-ant-oat01-ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef end"),
        "token [redacted] end"
    );
    let short = "short abcdefghijklmnopqrstuvwxyz01234 ok";
    assert_eq!(mask(short), short);
    assert_eq!(mask("   "), "");

    let long = mask(&"word ".repeat(50));
    let chars: Vec<char> = long.chars().collect();
    assert_eq!(chars.len(), MESSAGE_CHARS);
    assert_eq!(chars.last(), Some(&'…'));
    assert_ne!(chars[chars.len() - 2], ' ');
}

#[test]
fn a_text_can_be_given_more_room() {
    let text = format!("me@example.com {}", "\u{8a71}".repeat(400));
    let masked = mask_within(&text, 300);
    assert_eq!(masked.chars().count(), 300);
    assert!(masked.starts_with("[email] \u{8a71}"));
}

#[test]
fn mask_drops_other_escape_sequences() {
    assert_eq!(mask("a\u{1b}Pdata\u{1b}\\b"), "ab");
    assert_eq!(mask("\u{1b}]8;;x\u{1b}\\link"), "link");
    assert_eq!(mask("ok\u{1b}[12"), "ok");
    assert_eq!(mask("ok\u{1b}"), "ok");
    assert_eq!(mask("a\u{85}\u{9b}b"), "ab");
}
