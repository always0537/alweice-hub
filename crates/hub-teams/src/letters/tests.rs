use std::sync::Arc;

use hub_machines::messages::{self, InSight, Sight};
use serde_json::{Value, json};

use super::*;
use crate::fake::{HERE, HUB_HERE, World, view, with};
use crate::sight::TeamSight;

fn worker(id: &str, more: Value) -> Value {
    let mut view = with(id, more);
    view["lead"] =
        json!({"session": "L", "hub": HUB_HERE, "title": "Ship", "machine": "OFFICE-PC"});
    view
}

async fn world() -> World {
    let here = [view("L"), view("M"), worker("W", json!({}))];
    World::known(&here, &[worker("V", json!({}))]).await
}

fn mail(from: &str) -> Mail {
    Mail {
        from: messages::MailFrom {
            session: from.to_string(),
            title: "Ship".to_string(),
            agent: "Boss".to_string(),
            machine: "OFFICE-PC".to_string(),
        },
        text: "go on".to_string(),
    }
}

async fn send(world: &World, from: &str, to: &str) -> Option<Handed> {
    let teams = world.teams(true);
    let sight = TeamSight(Arc::downgrade(&teams));
    sight.send(to, &mail(from)).await
}

async fn marks(world: &World, is_on: bool, by: &str) -> Vec<(String, bool, bool, i64)> {
    let teams = world.teams(is_on);
    let seen = TeamSight(Arc::downgrade(&teams)).seen_by(by).await.unwrap();
    let marks = |seen: InSight| (seen.id, seen.is_worker, seen.is_lead, seen.unread);
    seen.into_iter().map(marks).collect()
}

fn mark(id: &str, is_worker: bool, is_lead: bool, unread: i64) -> (String, bool, bool, i64) {
    (id.to_string(), is_worker, is_lead, unread)
}

#[tokio::test(start_paused = true)]
async fn the_list_marks_the_team_and_what_was_not_read_yet() {
    let unread = json!({"unread": {"L": 1, "V": 2}});
    let here = [
        with("L", json!({"unread": {"W": 1, "M": 5}})),
        with("M", unread.clone()),
        worker("W", unread),
    ];
    let world = World::known(&here, &[worker("V", json!({}))]).await;
    let of_lead = [
        mark("L", false, false, 0),
        mark("M", false, false, 0),
        mark("W", true, false, 1),
        mark("V", true, false, 0),
    ];
    assert_eq!(marks(&world, true, "L").await, of_lead);
    let of_worker = [
        mark("L", false, true, 1),
        mark("W", false, false, 0),
        mark("V", false, false, 0),
    ];
    assert_eq!(marks(&world, true, "W").await, of_worker);
    let to_teammate = marks(&world, true, "V").await;
    assert_eq!(to_teammate[1], mark("W", false, false, 2));
    let outside = marks(&world, true, "M").await;
    let without = [mark("L", false, false, 0), mark("M", false, false, 0)];
    assert_eq!(outside, without);
    let while_off = marks(&world, false, "L").await;
    assert!(
        while_off
            .iter()
            .all(|(id, ..)| while_off.contains(&mark(id, false, false, 0)))
    );

    world.change_here("W", json!({"unread": {}}));
    world
        .wait_for(HERE, "W", |seen| seen.session.unread.is_empty())
        .await;
    assert_eq!(marks(&world, true, "L").await[2], mark("W", true, false, 0));
}

#[tokio::test(start_paused = true)]
async fn a_message_in_a_team_is_kept_until_it_is_read() {
    let world = world().await;
    for (from, to, kind) in [
        ("L", "W", Some(MailKind::Lead)),
        ("W", "L", None),
        ("V", "W", None),
    ] {
        assert_eq!(send(&world, from, to).await, Some(Handed::Delivered));
        let (reached, sent) = world.here.mails().pop().unwrap();
        assert_eq!((&*reached, sent.wake, sent.start), (to, true, true));
        assert_eq!((sent.mail.kind, &*sent.mail.text), (kind, "go on"));
        assert_eq!(sent.mail.from.session, from);
        assert!(Ulid::from_string(&sent.id).is_ok());
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_outside_a_team_goes_the_old_way() {
    let world = world().await;
    assert_eq!(send(&world, "L", "M").await, None);
    let teams = world.teams(false);
    let sight = TeamSight(Arc::downgrade(&teams));
    assert_eq!(sight.send("W", &mail("L")).await, None);
    assert_eq!(world.here.mails(), []);
}

#[tokio::test(start_paused = true)]
async fn a_message_that_cannot_be_handed_over_says_why() {
    let world = world().await;
    let offline = ActError::Offline {
        machine: "dev-box".to_string(),
    };
    let paused = ActError::refused("QUOTA_PAUSED", "The plan is almost used up.");
    let why = Handed::Refused("The plan is almost used up.".to_string());
    for (error, handed) in [
        (offline, Handed::Offline),
        (paused, why),
        (ActError::Unknown, Handed::Unknown),
    ] {
        world.there.fail(move |_| Some(error.clone()));
        assert_eq!(send(&world, "L", "V").await, Some(handed));
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_cut_off_is_handed_over_again_with_its_id() {
    let world = world().await;
    let mut left = 1;
    world.there.fail(move |_| {
        left -= 1;
        (left == 0).then_some(ActError::Unknown)
    });
    assert_eq!(send(&world, "L", "V").await, Some(Handed::Delivered));
    let calls = world.there.calls();
    assert_eq!((calls.len(), &calls[0]), (2, &calls[1]));
}

#[tokio::test(start_paused = true)]
async fn a_message_refused_after_it_was_cut_off_may_have_arrived() {
    let world = world().await;
    let mut calls = 0;
    world.there.fail(move |_| {
        calls += 1;
        let elsewhere = "This session was started by another Hub.";
        Some(match calls {
            1 => ActError::Unknown,
            _ => ActError::refused("STARTED_ELSEWHERE", elsewhere),
        })
    });
    assert_eq!(send(&world, "L", "V").await, Some(Handed::Unknown));
}
