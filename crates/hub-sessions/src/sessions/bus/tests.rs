use serde_json::{Value, json};

use crate::sessions::tests::Fixture;

fn as_json(event: &super::BusEvent) -> Value {
    serde_json::to_value(event).unwrap()
}

async fn next_json(sub: &mut super::Subscription) -> Value {
    as_json(&sub.next().await.unwrap())
}

/// `hello` of `run`, sent when the bus was at `seq`.
fn hello(run: &str, seq: u64) -> Value {
    json!({"machine": "local", "seq": 0, "type": "hello", "session": null,
           "data": {"run": run, "seq": seq}})
}

#[tokio::test]
async fn bus_counts_from_one() {
    let fx = Fixture::new();
    let sessions = fx.open();
    assert_eq!(sessions.seq(), 0);
    assert_eq!(sessions.publish("session.x", Some("01A"), json!({})), 1);
    assert_eq!(sessions.publish("session.x", Some("01A"), json!({})), 2);
    assert_eq!(sessions.seq(), 2);
    let run = sessions.run().to_string();
    assert_eq!(run.len(), 26);
    assert!(ulid::Ulid::from_string(&run).is_ok(), "{run}");
    assert_eq!(sessions.run(), run);
    assert_ne!(fx.open().run(), run);
}

#[tokio::test]
async fn subscribe_replays_after_since() {
    let fx = Fixture::new();
    let sessions = fx.open();
    for n in 1..=3 {
        sessions.publish("session.x", Some("01A"), json!({"n": n}));
    }
    let run = sessions.run().to_string();
    let mut sub = sessions.subscribe(1, Some(&run));
    let mut late = sessions.subscribe(3, Some(&run));
    assert_eq!(next_json(&mut sub).await, hello(&run, 3));
    assert_eq!(
        next_json(&mut sub).await,
        json!({"machine": "local", "seq": 2, "type": "session.x", "session": "01A", "data": {"n": 2}})
    );
    assert_eq!(next_json(&mut sub).await["seq"], 3);
    sessions.publish("session.y", None, json!({}));
    let fourth = next_json(&mut sub).await;
    assert_eq!(
        fourth,
        json!({"machine": "local", "seq": 4, "type": "session.y", "session": null, "data": {}})
    );
    assert_eq!(next_json(&mut late).await, hello(&run, 3));
    assert_eq!(next_json(&mut late).await, fourth);

    // Without a run: the same as this run.
    let mut none = sessions.subscribe(3, None);
    assert_eq!(next_json(&mut none).await, hello(&run, 4));
    assert_eq!(next_json(&mut none).await["seq"], 4);
    sessions.publish("session.z", None, json!({}));
    assert_eq!(next_json(&mut none).await["seq"], 5);
}

#[tokio::test]
async fn subscribe_resyncs_when_it_cannot_replay() {
    let fx = Fixture::new();
    let sessions = fx.open();
    for _ in 0..3 {
        sessions.publish("session.x", None, json!({}));
    }
    let run = sessions.run().to_string();
    let resync = |seq: u64| json!({"machine": "local", "seq": seq, "type": "resync", "session": null, "data": {}});

    // Another run: hello, resync, then only new messages.
    let mut sub = sessions.subscribe(1, Some("01JF9Q0000000000000000000"));
    assert_eq!(next_json(&mut sub).await, hello(&run, 3));
    assert_eq!(next_json(&mut sub).await, resync(3));
    sessions.publish("session.x", None, json!({}));
    assert_eq!(next_json(&mut sub).await["seq"], 4);

    // Older than the buffer.
    for _ in 4..10_005 {
        sessions.publish("session.x", None, json!({}));
    }
    assert_eq!(sessions.seq(), 10_005);
    let mut sub = sessions.subscribe(1, Some(&run));
    assert_eq!(next_json(&mut sub).await, hello(&run, 10_005));
    assert_eq!(next_json(&mut sub).await, resync(10_005));
    sessions.publish("session.x", None, json!({}));
    assert_eq!(next_json(&mut sub).await["seq"], 10_006);

    // seq 11 is still in the buffer (6..=10_006 are kept).
    let mut sub = sessions.subscribe(10, Some(&run));
    assert_eq!(next_json(&mut sub).await, hello(&run, 10_006));
    for seq in 11..=10_006 {
        assert_eq!(next_json(&mut sub).await["seq"], seq);
    }
}

#[tokio::test]
async fn lagging_subscribers_are_cut_off() {
    let fx = Fixture::new();
    let sessions = fx.open().with_bus_capacity(8);
    let mut sub = sessions.subscribe(0, None);
    for _ in 0..100 {
        sessions.publish("session.x", None, json!({}));
    }
    let mut got = 0;
    while sub.next().await.is_some() {
        got += 1;
        assert!(got <= 101, "never cut off");
    }
    // Cut off for good.
    assert!(sub.next().await.is_none());
    sessions.publish("session.x", None, json!({}));
    assert!(sub.next().await.is_none());
}

#[tokio::test]
async fn hello_gives_the_seq_it_was_sent_at() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let run = sessions.run().to_string();
    let mut empty = sessions.subscribe(0, Some(&run));
    assert_eq!(next_json(&mut empty).await, hello(&run, 0));
    for _ in 0..3 {
        sessions.publish("session.x", None, json!({}));
    }
    // What came before `hello.data.seq` is the replay; what comes after it, new.
    let mut sub = sessions.subscribe(0, Some(&run));
    assert_eq!(next_json(&mut sub).await, hello(&run, 3));
    for seq in 1..=3 {
        assert_eq!(next_json(&mut sub).await["seq"], seq);
    }
    sessions.publish("session.x", None, json!({}));
    assert_eq!(next_json(&mut sub).await["seq"], 4);
    assert_eq!(next_json(&mut empty).await["seq"], 1);
}
