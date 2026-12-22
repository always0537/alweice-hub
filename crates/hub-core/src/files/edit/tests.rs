use std::sync::Arc;
use std::time::Duration;

use super::save::{Check, Turns};

/// The web app's tests use the same table: both sides must count alike.
#[test]
fn the_check_of_a_text() {
    for (text, length, sum) in [
        ("", 0, 2_166_136_261),
        ("a", 1, 3_826_002_220),
        ("a\nb", 3, 686_081_808),
        ("中", 1, 677_484_088),
        ("😀", 2, 3_409_036_472),
        ("{\n  \"port\": 9000\n}\n", 19, 2_397_521_727),
    ] {
        assert_eq!(Check::of(text), Check { length, sum }, "{text:?}");
    }
}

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
