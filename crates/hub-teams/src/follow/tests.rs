use serde_json::json;
use tokio::time::timeout;

use crate::act::ActError;
use crate::acting::Place;
use crate::fake::{CAPACITY, HERE, THERE, WITHIN, World, view, with};

fn world() -> World {
    World::with(|here, there, _| {
        here.hold(&[view("H")]);
        there.hold(&[view("T")]);
    })
}

async fn connected() -> World {
    let world = world();
    world.wait_for(HERE, "H", |_| true).await;
    world.connect();
    world.wait_for(THERE, "T", |seen| seen.is_online).await;
    world
}

async fn lists(world: &World, at_least: usize) {
    let mut lists = world.there.lists_begun();
    let read = timeout(WITHIN, lists.wait_for(|lists| *lists >= at_least)).await;
    assert!(read.is_ok(), "{at_least} lists");
}

#[tokio::test(start_paused = true)]
async fn the_state_follows_this_machine_and_the_others() {
    let world = connected().await;
    world.change_here("H", json!({"title": "here"}));
    world.change_there("T", json!({"title": "there"}));
    let titled = |title: &'static str| move |seen: &crate::live::Seen| seen.session.title == title;
    world.wait_for(HERE, "H", titled("here")).await;
    world.wait_for(THERE, "T", titled("there")).await;
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_comes_back_is_read_again() {
    let world = connected().await;
    world.disconnect();
    world.wait_for(THERE, "T", |seen| !seen.is_online).await;
    world.there.hold(&[view("U")]);
    world.connect();
    world.wait_for(THERE, "U", |seen| seen.is_online).await;
    assert!(world.live.get(&Place::new(THERE, "T")).is_none());

    world
        .bus
        .publish("machine.removed", None, json!({"id": THERE}));
    world
        .wait("the removal", |live| {
            live.get(&Place::new(THERE, "U")).is_none()
        })
        .await;
}

#[tokio::test(start_paused = true)]
async fn the_last_list_stands_in_for_a_machine_out_of_reach() {
    let world = World::with(|here, there, hubs| {
        here.hold(&[view("H")]);
        there.hold(&[view("U")]);
        hubs.remember(THERE, &[view("T")]);
    });
    world.wait_for(HERE, "H", |_| true).await;
    let kept = world.live.get(&Place::new(THERE, "T")).unwrap();
    assert!(!kept.is_online);
    world.connect();
    world.wait_for(THERE, "U", |seen| seen.is_online).await;
    assert!(world.live.get(&Place::new(THERE, "T")).is_none());
}

#[tokio::test(start_paused = true)]
async fn a_feed_that_was_cut_off_is_made_up_for() {
    let world = connected().await;
    for n in 0..=CAPACITY + 1 {
        world
            .there
            .change("T", &json!({"title": format!("there {n}")}));
        world.hubs.say(1, "session.text", "T", json!({}));
        world
            .here
            .change("H", &json!({"title": format!("here {n}")}));
        world.bus.publish("session.text", Some("H"), json!({}));
    }
    let last = CAPACITY + 1;
    world
        .wait_for(THERE, "T", |seen| {
            seen.session.title == format!("there {last}")
        })
        .await;
    world
        .wait_for(HERE, "H", |seen| {
            seen.session.title == format!("here {last}")
        })
        .await;
}

#[tokio::test(start_paused = true)]
async fn an_event_during_the_list_after_a_cut_wins() {
    let world = connected().await;
    let begun = *world.there.lists_begun().borrow();
    let gate = world.there.hold_the_calls();
    for _ in 0..=CAPACITY + 1 {
        world.hubs.say(1, "session.text", "T", json!({}));
    }
    lists(&world, begun + 1).await;
    world.change_there("T", json!({"title": "newer than the list"}));
    world.follower.caught_up().await;
    gate.add_permits(10);
    world.wait("the list", |live| live.is_whole(THERE)).await;
    let session = world.live.get(&Place::new(THERE, "T")).unwrap().session;
    assert_eq!(session.title, "newer than the list");
}

#[tokio::test(start_paused = true)]
async fn another_run_of_the_other_hub_starts_over() {
    let world = connected().await;
    for n in 0..3 {
        world.change_there("T", json!({"title": format!("{n}")}));
    }
    world
        .wait_for(THERE, "T", |seen| seen.session.title == "2")
        .await;
    let begun = *world.there.lists_begun().borrow();
    world.there.runs_as("r2");
    world
        .bus
        .publish("machine.resync", None, json!({"id": THERE}));
    lists(&world, begun + 1).await;
    world.wait("the list", |live| live.is_whole(THERE)).await;
    world.change_there("T", json!({"title": "of the new run"}));
    world
        .wait_for(THERE, "T", |seen| seen.session.title == "of the new run")
        .await;
}

#[tokio::test(start_paused = true)]
async fn a_list_that_cannot_be_read_is_tried_again() {
    let world = World::with(|here, there, _| {
        here.hold(&[view("H")]);
        there.hold(&[view("T")]);
        let mut left = 2;
        there.fail(move |call| {
            let fails = call == "list" && left > 0;
            left -= usize::from(fails);
            fails.then_some(ActError::Unknown)
        });
    });
    world.connect();
    world.wait_for(THERE, "T", |_| true).await;
}

#[tokio::test(start_paused = true)]
async fn what_was_done_is_seen_at_once_and_stays() {
    let world = connected().await;
    let place = Place::new(THERE, "T");
    let gate = world.there.hold_the_calls();
    gate.add_permits(1);
    let lead = serde_json::from_value(
        json!({"session": "L", "hub": "01HUB", "title": "Ship", "machine": "PC"}),
    )
    .unwrap();
    world.acting.set_lead(&place, Some(lead)).await.unwrap();
    let lead_now = || {
        let seen = world.live.get(&place).unwrap();
        seen.session.lead.map(|lead| lead.session)
    };
    assert_eq!(lead_now().as_deref(), Some("L"));
    world.say_there(1, "T", json!({"lead": null}));
    world.follower.caught_up().await;
    assert_eq!(lead_now().as_deref(), Some("L"));
    gate.add_permits(10);
    let later = json!({"title": "later"});
    world.change_there("T", later);
    world
        .wait_for(THERE, "T", |seen| seen.session.title == "later")
        .await;
    assert_eq!(lead_now().as_deref(), Some("L"));
}

#[tokio::test(start_paused = true)]
async fn a_stop_counts_from_when_it_is_asked_for() {
    let world = World::with(|here, _, _| {
        here.hold(&[with("H", json!({"turnRunning": true}))]);
    });
    let place = Place::new(HERE, "H");
    world.wait_for(HERE, "H", |seen| seen.is_working).await;
    let gate = world.here.hold_the_calls();
    let acting = world.acting.clone();
    let of = place.clone();
    let stopping = tokio::spawn(async move { acting.stop(&of).await });
    world.wait_for(HERE, "H", |seen| !seen.is_working).await;
    gate.add_permits(1);
    stopping.await.unwrap().unwrap();
    assert!(!world.live.get(&place).unwrap().is_working);

    world
        .here
        .fail(|call| call.starts_with("end").then_some(ActError::Unknown));
    gate.add_permits(1);
    let ended = world.acting.end(&place).await;
    assert_eq!(ended, Err(ActError::Unknown));
    assert_eq!(world.here.calls(), ["stop H", "end H"]);
    assert!(world.live.get(&place).unwrap().is_working);
}

#[tokio::test(start_paused = true)]
async fn waiting_to_catch_up_ends_though_the_list_cannot_be_read() {
    let world = World::with(|here, _, _| {
        here.fail(|call| (call == "list").then_some(ActError::Unknown));
    });
    let caught_up = timeout(WITHIN, world.follower.caught_up()).await;
    assert!(caught_up.is_ok());
    assert!(!world.live.is_whole(HERE));
}

#[tokio::test(start_paused = true)]
async fn all_that_was_said_before_is_known_once_caught_up() {
    let world = connected().await;
    world.change_here("H", json!({"title": "here"}));
    world.change_there("T", json!({"title": "there"}));
    world.follower.caught_up().await;
    let title = |machine, id| {
        let seen = world.live.get(&Place::new(machine, id)).unwrap();
        seen.session.title
    };
    assert_eq!(title(HERE, "H"), "here");
    assert_eq!(title(THERE, "T"), "there");
}
