//! The quota types' JSON and the error text masking.

use serde_json::{Value, json};

use super::{MAIN_GROUP, MESSAGE_CHARS, Quota, QuotaGroup, QuotaWindow, mask};

#[test]
fn quota_serializes_as_designed() {
    let quota = Quota {
        extra: None,
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows: vec![QuotaWindow {
                id: "5h".to_string(),
                label: "5h".to_string(),
                used_bp: 2010,
                resets_at: Some(1796979600),
            }],
        }],
    };
    let text = serde_json::to_string(&quota).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"groups":[{"id":"main","label":null,"title":null,"windows":[
            {"id":"5h","label":"5h","usedBp":2010,"resetsAt":1796979600}]}]})
    );
    assert_eq!(serde_json::from_str::<Quota>(&text).unwrap(), quota);
}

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
fn mask_drops_other_escape_sequences() {
    // DCS up to the next escape, then `ESC \` (two characters).
    assert_eq!(mask("a\u{1b}Pdata\u{1b}\\b"), "ab");
    // An OSC ended by `ESC \` instead of BEL.
    assert_eq!(mask("\u{1b}]8;;x\u{1b}\\link"), "link");
    // Unfinished at the end.
    assert_eq!(mask("ok\u{1b}[12"), "ok");
    assert_eq!(mask("ok\u{1b}"), "ok");
    // C1 controls.
    assert_eq!(mask("a\u{85}\u{9b}b"), "ab");
}
