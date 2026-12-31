use std::sync::atomic::{AtomicUsize, Ordering};

use hub_base::API_VERSION;
use serde_json::json;

use super::super::tests::{harness, m1, row, status_json};
use super::*;

fn counting() -> (Arc<AtomicUsize>, Coalesced) {
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    let coalesced = Coalesced::spawn(EVERY, move || {
        let counted = counted.clone();
        async move {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    (reads, coalesced)
}

async fn settle() {
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_burst_of_changes_is_one_read_every_two_seconds() {
    let (reads, coalesced) = counting();
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 0);

    coalesced.poke();
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    for _ in 0..10 {
        coalesced.poke();
        tokio::time::advance(Duration::from_millis(100)).await;
        settle().await;
    }
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    coalesced.poke();
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 3);
}

#[tokio::test(start_paused = true)]
async fn dropping_it_ends_the_reads() {
    let (reads, coalesced) = counting();
    drop(coalesced);
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[test]
fn only_list_changes_read_the_list_again() {
    for kind in [
        "session.added",
        "session.removed",
        "session.updated",
        "session.state",
    ] {
        assert!(changes_the_list(kind, &Value::Null), "{kind}");
    }
    for kind in [
        "session.text",
        "session.tool",
        "session.turn",
        "machine.state",
        "hello",
        "resync",
    ] {
        assert!(!changes_the_list(kind, &Value::Null), "{kind}");
    }
}

#[test]
fn a_patch_that_moves_a_session_in_or_out_of_a_team_reads_the_list_again() {
    let reads = |data: Value| changes_the_list("session.patch", &data);
    assert!(reads(
        json!({"lead": null, "report": null, "pinnedAt": null})
    ));
    assert!(reads(json!({"lead": {"session": "01MA"}})));
    assert!(reads(json!({"team": null})));
    for data in [
        json!({"attention": "done"}),
        json!({"report": {"no": 1, "read": 0}}),
        json!({"unread": {}}),
        json!({"asks": []}),
    ] {
        assert!(!reads(data.clone()), "{data}");
    }
}

#[tokio::test]
async fn a_launch_that_comes_while_the_list_is_read_stays() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    machines
        .launches()
        .keep(&m1(), Kind::Session, "ended:old")
        .await;
    machines
        .launches()
        .keep(&m1(), Kind::Session, "resumed:old")
        .await;
    let giving = machines.clone();
    let app = axum::Router::new().route(
        "/api/sessions",
        axum::routing::get(move || {
            let machines = giving.clone();
            async move {
                machines
                    .launches()
                    .keep(&m1(), Kind::Session, "new:new")
                    .await;
                machines
                    .launches()
                    .keep(&m1(), Kind::Session, "resumed:new")
                    .await;
                axum::Json(json!({"sessions": [
                    {"id": "ended", "owner": null},
                    {"id": "resumed", "owner": null},
                ]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let connecting = machines.clone();
    let task = tokio::spawn(async move { connecting.connect(&m1()).await });
    let _forward = h.up_to_forward(port).await;
    let status = status_json(Some("hub-m1"), json!(true), false);
    h.after_forward(&status, "t", API_VERSION).await;
    task.await.unwrap();

    machines.read_session_list(&m1()).await;
    let mut left = machines.launches().of_machine(&m1(), Kind::Session).await;
    left.sort();
    let new = |s: &str| (s.to_string(), "new".to_string());
    assert_eq!(left, [new("new"), new("resumed")]);
}
