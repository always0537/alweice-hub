use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

async fn number_of_the_run(
    done: &Once<&'static str, u32>,
    runs: &Arc<AtomicU32>,
    id: &'static str,
) -> u32 {
    let runs = runs.clone();
    done.once(id, || async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        runs.fetch_add(1, Ordering::SeqCst) + 1
    })
    .await
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_request_is_done_once_in_ten_minutes() {
    let (done, runs) = (Once::default(), Arc::default());
    let both = tokio::join!(
        number_of_the_run(&done, &runs, "a"),
        number_of_the_run(&done, &runs, "a")
    );
    assert_eq!(both, (1, 1));
    assert_eq!(number_of_the_run(&done, &runs, "b").await, 2);

    tokio::time::sleep(KEPT - Duration::from_secs(5)).await;
    assert_eq!(number_of_the_run(&done, &runs, "a").await, 1);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(number_of_the_run(&done, &runs, "a").await, 3);
}

#[tokio::test(start_paused = true)]
async fn a_request_cut_off_does_not_stop_it() {
    let (done, runs) = (Once::default(), Arc::default());
    let cut = Duration::from_millis(100);
    let request = tokio::time::timeout(cut, number_of_the_run(&done, &runs, "a"));
    assert!(request.await.is_err());
    assert_eq!(number_of_the_run(&done, &runs, "a").await, 1);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}
