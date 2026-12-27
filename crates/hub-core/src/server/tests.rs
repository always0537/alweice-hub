use std::convert::Infallible;

use axum::body::Bytes;
use futures_util::stream;
use tokio::time::Instant;

use super::*;

/// A body of `chunks` chunks, each `every` after the one before, then quiet for ever, or its end
/// when `ends`; `left` counts the chunks not read yet.
fn body(chunks: usize, every: Duration, ends: bool, left: Arc<Mutex<usize>>) -> Body {
    *left.lock().unwrap() = chunks;
    Body::from_stream(stream::unfold(left, move |left| async move {
        if *left.lock().unwrap() == 0 {
            if ends {
                return None;
            }
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(every).await;
        *left.lock().unwrap() -= 1;
        Some((Ok::<_, Infallible>(Bytes::from_static(b"x")), left))
    }))
}

#[tokio::test(start_paused = true)]
async fn a_refused_body_is_read_to_its_end() {
    let left = Arc::default();
    let start = Instant::now();
    read_away(body(3, Duration::ZERO, true, Arc::clone(&left))).await;
    assert_eq!(*left.lock().unwrap(), 0);
    assert!(start.elapsed() < REFUSED_IDLE, "{:?}", start.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_refused_body_gone_quiet_is_let_go() {
    let left = Arc::default();
    let start = Instant::now();
    read_away(body(1, Duration::ZERO, false, Arc::clone(&left))).await;
    assert_eq!(*left.lock().unwrap(), 0);
    let took = start.elapsed();
    assert!(took >= REFUSED_IDLE && took < REFUSED_LIMIT, "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn a_refused_body_that_goes_on_is_let_go() {
    let left = Arc::default();
    let start = Instant::now();
    read_away(body(1000, REFUSED_IDLE / 2, true, Arc::clone(&left))).await;
    assert!(*left.lock().unwrap() > 0);
    let took = start.elapsed();
    assert!(
        took >= REFUSED_LIMIT && took < REFUSED_LIMIT + REFUSED_IDLE,
        "{took:?}"
    );
}
