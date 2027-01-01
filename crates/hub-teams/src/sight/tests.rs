use serde_json::{Value, json};

use super::*;
use crate::fake::{HUB_HERE, World, view, with};

fn session(view: Value) -> Session {
    Session::read(&view).unwrap()
}

fn worker(id: &str, lead: &str) -> Session {
    let lead = json!({"session": lead, "hub": "01HUB", "title": "Ship", "machine": "PC"});
    session(with(id, json!({ "lead": lead })))
}

fn everyone() -> Vec<Session> {
    vec![
        session(view("ALONE")),
        session(view("LEAD")),
        worker("W1", "LEAD"),
        worker("W2", "LEAD"),
        session(view("OTHER")),
        worker("V1", "OTHER"),
    ]
}

fn seen_by(id: &str) -> Vec<String> {
    let all = everyone();
    let by = all.iter().find(|session| session.id == id);
    let seen = all.iter().filter(|other| sees(by, other));
    seen.map(|session| session.id.clone()).collect()
}

#[test]
fn a_lead_sees_the_leads_and_its_own_workers() {
    assert_eq!(seen_by("LEAD"), ["ALONE", "LEAD", "W1", "W2", "OTHER"]);
    assert_eq!(seen_by("ALONE"), ["ALONE", "LEAD", "OTHER"]);
}

#[test]
fn a_worker_sees_its_lead_and_the_workers_of_the_same_team() {
    assert_eq!(seen_by("W1"), ["LEAD", "W1", "W2"]);
    assert_eq!(seen_by("V1"), ["OTHER", "V1"]);
}

#[test]
fn a_session_not_known_sees_only_leads() {
    assert_eq!(seen_by("NOBODY"), ["ALONE", "LEAD", "OTHER"]);
}

#[tokio::test(start_paused = true)]
async fn a_team_of_another_hub_is_run_elsewhere_with_its_workers() {
    let led = |id: &str, hub: &str, owner: Value| {
        let team = json!({"hub": hub, "held": false, "elsewhere": []});
        with(id, json!({ "team": team, "owner": owner }))
    };
    let of = |id: &str, lead: &str| {
        let lead = json!({"session": lead, "hub": HUB_HERE, "title": "Ship", "machine": "PC"});
        with(id, json!({ "lead": lead }))
    };
    let here = [
        led("OURS", HUB_HERE, json!("self")),
        led("ENDED", "01HUA", Value::Null),
        led("THEIRS", "01HUA", json!("the hub before")),
        of("W1", "OURS"),
        of("W2", "THEIRS"),
        of("W3", "THEIRS"),
    ];
    let world = World::known(&here, &[]).await;
    let teams = world.teams();
    let sight = TeamSight(std::sync::Arc::downgrade(&teams));
    for (by, expected) in [("OURS", vec!["ENDED"]), ("W2", vec!["W2", "W3"])] {
        let seen = sight.seen_by(by).await.unwrap().into_iter();
        let elsewhere = seen.filter(|seen| seen.is_run_elsewhere);
        let ids: Vec<String> = elsewhere.map(|seen| seen.id).collect();
        assert_eq!(ids, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn one_that_another_hub_runs_is_out_of_sight() {
    let world = World::known(
        &[
            view("ME"),
            with("THEIRS", json!({"owner": "another hub"})),
            with("ENDED", json!({"owner": null, "state": "ended"})),
        ],
        &[],
    )
    .await;
    let teams = world.teams();
    let sight = TeamSight(std::sync::Arc::downgrade(&teams));
    let seen = sight.seen_by("ME").await.unwrap().into_iter();
    let mut seen: Vec<(String, Reach)> = seen.map(|seen| (seen.id, seen.reach)).collect();
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    let ids: Vec<&str> = seen.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["ENDED", "ME"]);
    assert!(matches!(
        (&seen[0].1, &seen[1].1),
        (Reach::Ended, Reach::Running)
    ));
}

#[tokio::test(start_paused = true)]
async fn the_sessions_of_another_hub_are_not_seen_and_those_out_of_reach_are() {
    let owned = |id: &str, owner: Value| with(id, json!({ "owner": owner }));
    let here = [
        view("OURS"),
        owned("ENDED", Value::Null),
        owned("THEIRS", json!("another hub")),
    ];
    let there = [
        view("X"),
        owned("DONE", Value::Null),
        owned("Y", json!("another hub")),
    ];
    let world = World::known(&here, &there).await;
    let teams = world.teams();
    let sight = TeamSight(std::sync::Arc::downgrade(&teams));
    let seen = async || {
        let seen = sight.seen_by("OURS").await.unwrap().into_iter();
        let mut seen: Vec<_> = seen
            .map(|seen| (seen.id, seen.machine_name, seen.reach))
            .collect();
        seen.sort_by(|one, other| one.0.cmp(&other.0));
        seen
    };
    let expected = |running: Reach, ended: Reach| {
        [
            ("DONE", "dev-box", ended),
            ("ENDED", "OFFICE-PC", Reach::Ended),
            ("OURS", "OFFICE-PC", Reach::Running),
            ("X", "dev-box", running),
        ]
        .map(|(id, machine, reach)| (id.to_string(), machine.to_string(), reach))
    };
    assert_eq!(seen().await, expected(Reach::Running, Reach::Ended));
    world.disconnect();
    world.wait_for("m1", "X", |seen| !seen.is_online).await;
    assert_eq!(seen().await, expected(Reach::Offline, Reach::Offline));
}
