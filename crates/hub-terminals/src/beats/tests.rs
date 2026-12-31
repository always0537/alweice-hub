use tokio::time::advance;

use super::*;

const STALE_AFTER: Duration = Duration::from_secs(6);
const MOMENT: Duration = Duration::from_millis(1);

#[tokio::test(start_paused = true)]
async fn a_beat_is_fresh_for_a_while() {
    let beats = Beats::new(STALE_AFTER);
    assert!(!beats.is_fresh(1));
    assert_eq!((beats.issue(), beats.issue()), (1, 2));
    advance(STALE_AFTER - MOMENT).await;
    assert_eq!(beats.issue(), 3);
    assert!(beats.is_fresh(1) && !beats.is_fresh(4));
    advance(MOMENT).await;
    assert!(!beats.is_fresh(1) && !beats.is_fresh(2) && beats.is_fresh(3));
    assert_eq!(beats.issue(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_beat_does_not_age_while_the_hub_reads_nothing() {
    let beats = Beats::new(STALE_AFTER);
    beats.issue();
    advance(STALE_AFTER - MOMENT).await;
    beats
        .without_aging(async {
            advance(STALE_AFTER).await;
            beats.issue();
            advance(STALE_AFTER).await;
        })
        .await;
    assert!(beats.is_fresh(1) && beats.is_fresh(2));
    advance(MOMENT).await;
    assert!(!beats.is_fresh(1) && beats.is_fresh(2));
    advance(STALE_AFTER - MOMENT).await;
    assert!(!beats.is_fresh(2));
}
