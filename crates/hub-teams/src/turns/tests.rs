use futures_util::FutureExt;

use super::*;

#[tokio::test]
async fn changes_of_one_team_wait_for_each_other() {
    let turns = Turns::default();
    let first = turns.turn("L").await;
    assert!(turns.turn("L").now_or_never().is_none());
    assert!(turns.turn("M").now_or_never().is_some());
    drop(first);
    assert!(turns.turn("L").now_or_never().is_some());
}
