use tokio::time::Instant;

use super::*;
use crate::act::ActError;
use crate::fake::{HERE, THERE, World, view};

const A_MINUTE: Option<Duration> = Some(Duration::from_secs(60));

async fn world() -> World {
    let world = World::known(&[], &[view("X")]).await;
    world.lose_the_machine().await;
    world
}

#[tokio::test(start_paused = true)]
async fn a_machine_is_up_once_its_list_is_read() {
    let world = world().await;
    let teams = world.teams();
    assert_eq!(teams.reach(HERE, None).await, Reached::Up);
    assert!(world.hubs.asked_to_reach().is_empty());
    let gate = world.there.hold_the_calls();
    let mut lists = world.there.lists_begun();
    lists.mark_unchanged();
    let read_it = async {
        lists.changed().await.unwrap();
        assert!(!world.live.is_whole(THERE));
        gate.add_permits(1);
    };
    let reaching = teams.reach(THERE, None);
    let (reached, (), ()) = tokio::join!(reaching, world.come_back_once_asked(), read_it);
    assert_eq!(reached, Reached::Up);
    assert!(world.live.is_whole(THERE));
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_cannot_be_connected_or_goes_again_is_offline() {
    let world = World::known(&[], &[]).await;
    world.disconnect();
    let teams = world.teams();
    assert_eq!(teams.reach(THERE, A_MINUTE).await, Reached::Offline);

    world.hubs.keep_connecting();
    let _never_read = world.there.hold_the_calls();
    let mut lists = world.there.lists_begun();
    lists.mark_unchanged();
    let goes_again = async {
        lists.changed().await.unwrap();
        world.disconnect();
    };
    let reaching = teams.reach(THERE, None);
    let (reached, (), ()) = tokio::join!(reaching, world.come_back_once_asked(), goes_again);
    assert_eq!(reached, Reached::Offline);
}

#[tokio::test(start_paused = true)]
async fn what_takes_too_long_is_still_tried() {
    let world = world().await;
    let teams = world.teams();
    let begun = Instant::now();
    assert_eq!(teams.reach(THERE, A_MINUTE).await, Reached::StillTrying);
    assert_eq!(Some(begun.elapsed()), A_MINUTE);

    world.there.fail(|_| Some(ActError::Unknown));
    let begun = Instant::now();
    let reaching = teams.reach(THERE, None);
    let (reached, ()) = tokio::join!(reaching, world.come_back_once_asked());
    assert_eq!(reached, Reached::StillTrying);
    assert_eq!(begun.elapsed().as_secs(), 30);
}
