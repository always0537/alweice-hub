use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ulid::Ulid;

use super::*;
use crate::messages::Received;
use crate::sessions::{Delivered, SessionError};

const ID: Ulid = Ulid(1);

/// Hands a mail over in a second, counted in `runs`.
async fn once(received: &Received, runs: &Arc<AtomicUsize>, id: Ulid) -> Delivered {
    let runs = runs.clone();
    received
        .once(id, || async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            runs.fetch_add(1, Ordering::SeqCst);
            (Err(SessionError::SessionEnded), None)
        })
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_mail_is_handed_over_once_in_ten_minutes() {
    let (received, runs) = (Received::default(), Arc::default());
    let ran = |runs: &Arc<AtomicUsize>| runs.load(Ordering::SeqCst);
    let ended = Err(SessionError::SessionEnded);
    let (one, two) = tokio::join!(once(&received, &runs, ID), once(&received, &runs, ID));
    assert_eq!((one.0, two.0), (ended.clone(), ended.clone()));
    assert_eq!(ran(&runs), 1);
    assert_eq!(once(&received, &runs, Ulid(2)).await.0, ended);
    assert_eq!(ran(&runs), 2);

    tokio::time::sleep(KEPT - Duration::from_secs(5)).await;
    assert_eq!(once(&received, &runs, ID).await.0, ended);
    assert_eq!(ran(&runs), 2);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(once(&received, &runs, ID).await.0, ended);
    assert_eq!(ran(&runs), 3);
}

#[tokio::test(start_paused = true)]
async fn a_request_cut_off_does_not_stop_it() {
    let (received, runs) = (Received::default(), Arc::default());
    let cut = Duration::from_millis(100);
    let request = tokio::time::timeout(cut, once(&received, &runs, ID));
    assert!(request.await.is_err());
    let again = once(&received, &runs, ID).await;
    assert_eq!(again.0, Err(SessionError::SessionEnded));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}
