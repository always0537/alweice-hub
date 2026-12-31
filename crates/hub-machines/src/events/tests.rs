use hub_base::bus::Bus;

use super::*;
use crate::machines::relay::{Buffers, RemoteEvent};

fn cursors(query: &str) -> Option<Vec<Cursor>> {
    let uri: Uri = format!("/api/events?{query}").parse().unwrap();
    machine_cursors(&uri)
}

fn cursor(id: &str, run: &str, seq: u64) -> Cursor {
    Cursor {
        id: id.into(),
        run: run.into(),
        seq,
    }
}

#[test]
fn no_m_key_is_an_older_web_app() {
    assert_eq!(cursors("since=0"), None);
    assert_eq!(cursors("since=0&run=01JRUN&mm=a:b:1"), None);
}

#[test]
fn every_m_is_one_machines_cursor() {
    assert_eq!(
        cursors("since=3&run=R&m=m1:01JRUNA:12&m=m2:01JRUNB:0"),
        Some(vec![
            cursor("m1", "01JRUNA", 12),
            cursor("m2", "01JRUNB", 0)
        ])
    );
    assert_eq!(
        cursors("since=3&m=m1%3A01JRUNA%3A12"),
        Some(vec![cursor("m1", "01JRUNA", 12)])
    );
    assert_eq!(cursors("m=a:b:RUN:7"), Some(vec![cursor("a:b", "RUN", 7)]));
}

#[test]
fn an_empty_or_broken_m_is_left_out_but_still_says_newer() {
    assert_eq!(cursors("since=0&m="), Some(vec![]));
    for bad in [
        "m=m1",
        "m=m1:R",
        "m=m1:R:x",
        "m=m1:R:-1",
        "m=m1:R:",
        "m=:R:1",
        "m=m1::1",
        "m=m1:R:+1",
        "m=m1:R:99999999999999999999999",
    ] {
        assert_eq!(cursors(&format!("since=0&{bad}")), Some(vec![]), "{bad}");
    }
    assert_eq!(
        cursors("since=0&m=bad&m=m1:R:4"),
        Some(vec![cursor("m1", "R", 4)])
    );
}

fn relay(query: &str) -> bool {
    let uri: Uri = format!("/api/events?{query}").parse().unwrap();
    says_relay(&uri)
}

#[test]
fn only_relay_1_is_a_relay() {
    assert!(relay("since=0&relay=1"));
    assert!(relay("since=0&m=m1:R:1&relay=1&m=m2:R:2"));
    for query in [
        "since=0",
        "since=0&relay=0",
        "since=0&relay=true",
        "since=0&relay=",
        "since=0&relay",
        "since=0&relay=01",
        "since=0&relays=1",
    ] {
        assert!(!relay(query), "{query}");
    }
}

#[test]
fn viewers_is_a_whole_number_from_0() {
    assert_eq!(viewers(r#"{"type":"viewers","browsers":0}"#), Some(0));
    assert_eq!(viewers(r#"{"type":"viewers","browsers":2}"#), Some(2));
    assert_eq!(
        viewers(r#"{"browsers":1,"type":"viewers","more":true}"#),
        Some(1)
    );
    for text in [
        r#"{"type":"viewers","browsers":-1}"#,
        r#"{"type":"viewers","browsers":"1"}"#,
        r#"{"type":"viewers","browsers":1.5}"#,
        r#"{"type":"viewers","browsers":null}"#,
        r#"{"type":"viewers"}"#,
        r#"{"type":"other","browsers":1}"#,
        r#"{"browsers":1}"#,
        r#"[{"type":"viewers","browsers":1}]"#,
        "not json",
        "",
    ] {
        assert_eq!(viewers(text), None, "{text}");
    }
}

#[tokio::test]
async fn the_resync_of_a_machine_is_sent_before_its_new_events() {
    for _ in 0..50 {
        let bus = Bus::new();
        let mut buffers = Buffers::new(16);
        let mut feed = Feed {
            local: bus.subscribe(0, None),
            remote: Some(buffers.subscribe(&[])),
        };
        buffers.push(RemoteEvent {
            machine: "m1".into(),
            seq: 1,
            kind: "session.text".into(),
            session: None,
            data: json!({}),
            is_new: true,
        });
        bus.publish("machine.resync", None, json!({"id": "m1"}));
        let mut sent = Vec::new();
        for _ in 0..3 {
            let event = feed.next().await.unwrap().unwrap();
            let event: serde_json::Value = serde_json::from_str(&event).unwrap();
            sent.push(event["type"].as_str().unwrap().to_string());
        }
        assert_eq!(sent, ["hello", "machine.resync", "session.text"]);
    }
}
