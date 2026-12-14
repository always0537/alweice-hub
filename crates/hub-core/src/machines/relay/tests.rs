use serde_json::json;

use super::*;

fn event(id: &str, seq: u64) -> RemoteEvent {
    RemoteEvent {
        machine: id.to_string(),
        seq,
        kind: "session.text".to_string(),
        session: Some("S1".to_string()),
        data: json!({"n": seq}),
    }
}

fn cursor(id: &str, run: &str, seq: u64) -> Cursor {
    Cursor {
        id: id.to_string(),
        run: run.to_string(),
        seq,
    }
}

/// `n` events of `id` (seq 1 to `n`) in run `run`.
fn buffers_with(id: &str, run: &str, n: u64) -> Buffers {
    let mut b = Buffers::new(16);
    b.hello(id, run);
    for seq in 1..=n {
        b.push(event(id, seq));
    }
    b
}

fn backlog_seqs(s: &RemoteSubscription) -> Vec<u64> {
    s.backlog.iter().map(|e| e.seq).collect()
}

#[test]
fn each_machine_keeps_its_last_ten_thousand() {
    let mut b = buffers_with("m1", "R1", BUFFER as u64 + 1);
    b.hello("m2", "R2");
    b.push(event("m2", 1));
    let m1 = &b.kept["m1"];
    assert_eq!(m1.buffer.len(), BUFFER);
    assert_eq!(m1.buffer.front().unwrap().seq, 2);
    assert_eq!(m1.buffer.back().unwrap().seq, BUFFER as u64 + 1);
    // The other machine's are not pushed out.
    assert_eq!(b.kept["m2"].buffer.len(), 1);
    // A cursor before the oldest kept: read it again.
    let s = b.subscribe(&[cursor("m1", "R1", 0), cursor("m2", "R2", 0)]);
    assert_eq!(s.resync, ["m1"]);
    assert_eq!(backlog_seqs(&s), [1]);
    // Right at the oldest kept: all of them.
    let s = b.subscribe(&[cursor("m1", "R1", 1)]);
    assert_eq!(s.backlog.len(), BUFFER);
}

#[test]
fn a_cursor_of_the_same_run_gets_what_came_after_it() {
    let b = buffers_with("m1", "R1", 5);
    let s = b.subscribe(&[cursor("m1", "R1", 2)]);
    assert_eq!(backlog_seqs(&s), [3, 4, 5]);
    assert!(s.resync.is_empty());
    assert_eq!(
        s.runs,
        BTreeMap::from([("m1".to_string(), "R1".to_string())])
    );
    // Up to date: nothing to give, nothing to read again.
    let s = b.subscribe(&[cursor("m1", "R1", 5)]);
    assert!(s.backlog.is_empty() && s.resync.is_empty());
}

#[test]
fn another_run_or_no_cursor_reads_the_machine_again() {
    let b = buffers_with("m1", "R1", 5);
    let s = b.subscribe(&[cursor("m1", "R0", 2)]);
    assert_eq!(s.resync, ["m1"]);
    assert!(s.backlog.is_empty());
    let s = b.subscribe(&[]);
    assert_eq!(s.resync, ["m1"]);
    let s = b.subscribe(&[cursor("other", "R1", 2)]);
    assert_eq!(s.resync, ["m1"]);
}

#[test]
fn a_paused_machine_is_neither_listed_nor_read_again() {
    let mut b = buffers_with("m1", "R1", 5);
    b.pause("m1");
    let s = b.subscribe(&[]);
    assert!(s.runs.is_empty() && s.resync.is_empty() && s.backlog.is_empty());
    // Its events wait for its next connection, from where it was.
    assert_eq!(b.cursor("m1"), (5, Some("R1".to_string())));
    // The same run again keeps them; another drops them.
    assert!(!b.hello("m1", "R1"));
    assert_eq!(b.kept["m1"].buffer.len(), 5);
    assert!(b.hello("m1", "R2"));
    assert!(b.kept["m1"].buffer.is_empty());
    assert_eq!(b.cursor("m1"), (0, Some("R2".to_string())));
    b.forget("m1");
    assert_eq!(b.cursor("m1"), (0, None));
}

#[test]
fn resync_drops_the_kept_events_and_counts_from_its_seq() {
    let mut b = buffers_with("m1", "R1", 5);
    b.resync("m1", 40);
    assert!(b.kept["m1"].buffer.is_empty());
    assert_eq!(b.cursor("m1"), (40, Some("R1".to_string())));
    // A browser at 40 of this run has everything; one at 5 must read it again.
    assert!(b.subscribe(&[cursor("m1", "R1", 40)]).resync.is_empty());
    assert_eq!(b.subscribe(&[cursor("m1", "R1", 5)]).resync, ["m1"]);
}

#[tokio::test]
async fn new_events_reach_a_subscriber_after_its_backlog() {
    let mut b = buffers_with("m1", "R1", 2);
    let mut s = b.subscribe(&[cursor("m1", "R1", 1)]);
    b.push(event("m1", 3));
    assert_eq!(s.next().await.unwrap().seq, 2);
    assert_eq!(s.next().await.unwrap().seq, 3);
}

#[test]
fn a_relayed_event_is_the_remotes_with_the_machine_id() {
    let e = event("m1", 7);
    assert_eq!(
        serde_json::to_value(&e).unwrap(),
        json!({"machine": "m1", "seq": 7, "type": "session.text", "session": "S1",
               "data": {"n": 7}})
    );
}

#[test]
fn viewers_are_told_again_between_none_and_some() {
    assert!(viewers_due(0, 1));
    assert!(viewers_due(2, 0));
    assert!(!viewers_due(1, 2));
    assert!(!viewers_due(2, 1));
    assert!(!viewers_due(0, 0));
}

#[test]
fn the_viewers_message() {
    let Message::Text(text) = viewers(2) else {
        panic!("not text");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"type": "viewers", "browsers": 2})
    );
}
