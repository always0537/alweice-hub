use std::sync::Arc;
use std::time::Duration;

use super::Turns;

#[tokio::test(start_paused = true)]
async fn a_file_has_one_turn_at_a_time_and_is_forgotten_after() {
    let turns = Arc::new(Turns::default());
    let first = turns.turn("a".to_string()).await;
    let other = turns.turn("b".to_string()).await;
    let mut waiting = tokio::spawn({
        let turns = turns.clone();
        async move { turns.turn("a".to_string()).await }
    });
    // The paused clock moves on only when nothing is left to run.
    let early = tokio::time::timeout(Duration::from_secs(1), &mut waiting).await;
    assert!(early.is_err());
    drop(first);
    let second = waiting.await.unwrap();
    assert_eq!(turns.kept(), 2);
    drop((second, other));
    assert_eq!(turns.kept(), 0);
}
