use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Semaphore;

use super::*;

#[tokio::test]
async fn who_comes_later_gets_the_same_result() {
    let turns = Turns::new();
    let (runs, gate) = (Arc::new(AtomicUsize::new(0)), Arc::new(Semaphore::new(0)));
    let start = |key| {
        let (runs, gate) = (runs.clone(), gate.clone());
        turns.join_or_start(key, async move {
            let run = runs.fetch_add(1, Ordering::SeqCst);
            gate.acquire().await.unwrap().forget();
            run
        })
    };
    let open = async {
        while runs.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
        gate.add_permits(3);
    };
    let (a, b, other, ()) = tokio::join!(start("a"), start("a"), start("b"), open);
    assert_eq!((a, b, other), (Some(0), Some(0), Some(1)));
    assert_eq!(start("a").await, Some(2));
}

#[tokio::test]
async fn work_that_panics_is_started_anew_the_next_time() {
    let turns = Turns::<u8>::new();
    assert_eq!(turns.join_or_start("a", async { panic!("x") }).await, None);
    assert_eq!(turns.join_or_start("a", async { 1 }).await, Some(1));
}

#[tokio::test]
async fn stopping_ends_the_work() {
    let turns = Turns::<u8>::new();
    let stop = async {
        while turns.lock().is_empty() {
            tokio::task::yield_now().await;
        }
        turns.stop().await;
    };
    let (ended, ()) = tokio::join!(turns.join_or_start("a", std::future::pending()), stop);
    assert_eq!(ended, None);
    assert!(turns.lock().is_empty());
}
