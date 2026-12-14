use std::sync::atomic::{AtomicUsize, Ordering};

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

/// Lets the spawned task run what it can without the clock moving.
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

    // The first change is read at once.
    coalesced.poke();
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // Ten more within the two seconds: one more read, when they are up.
    for _ in 0..10 {
        coalesced.poke();
        tokio::time::advance(Duration::from_millis(100)).await;
        settle().await;
    }
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    // Nothing new: no more reads.
    tokio::time::advance(Duration::from_secs(10)).await;
    settle().await;
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    // A change long after is read at once again.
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
        assert!(changes_the_list(kind), "{kind}");
    }
    for kind in [
        "session.text",
        "session.tool",
        "session.turn",
        "machine.state",
        "hello",
        "resync",
    ] {
        assert!(!changes_the_list(kind), "{kind}");
    }
}
