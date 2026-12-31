use std::sync::Arc;

use hub_machines::messages::Sight;
use serde_json::json;

use super::*;
use crate::fake::{HUB_HERE, HUB_THERE, World, view, with};
use crate::sight::TeamSight;

fn worker(id: &str, lead: &str) -> Value {
    let lead = json!({"session": lead, "hub": HUB_HERE, "title": "Ship", "machine": "OFFICE-PC"});
    with(id, json!({ "lead": lead, "turnRunning": true }))
}

async fn world() -> World {
    let here = [
        view("L"),
        view("M"),
        worker("W", "L"),
        worker("X", "L"),
        worker("Y", "M"),
    ];
    World::known(&here, &[worker("V", "L")]).await
}

async fn call(world: &World, by: &str, tool: &str, args: Value) -> Result<String, String> {
    let teams = world.teams(true);
    let sight = TeamSight(Arc::downgrade(&teams));
    match sight.call(by, tool, &args).await {
        Some(ToolOutcome::Ok(text)) => Ok(text),
        Some(ToolOutcome::Err(text)) => Err(text),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn a_lead_stops_and_ends_its_own_workers() {
    let world = world().await;
    let of = |worker: &str| json!({ "worker": worker });
    let stopped = call(&world, "L", "stop_worker", of("W")).await;
    assert_eq!(stopped, Ok(STOPPED.to_string()));
    let ended = call(&world, "L", "end_worker", of("V")).await;
    assert_eq!(ended, Ok(ENDED.to_string()));
    assert_eq!(world.here.calls(), ["stop W"]);
    assert_eq!(world.there.calls(), ["end V"]);
}

#[tokio::test(start_paused = true)]
async fn nobody_stops_or_ends_a_session_that_is_not_its_worker() {
    let world = world().await;
    for tool in ["stop_worker", "end_worker"] {
        for (by, other) in [("L", "Y"), ("L", "M"), ("L", "L"), ("W", "X"), ("?", "W")] {
            let told = call(&world, by, tool, json!({ "worker": other })).await;
            assert_eq!(told, Err(NOT_YOURS.to_string()), "{by} {tool} {other}");
        }
        let told = call(&world, "L", tool, json!({"worker": 1})).await;
        let why = "\"worker\" must be the id of one of your workers.";
        assert_eq!(told, Err(why.to_string()));
    }
    assert_eq!(world.here.calls(), Vec::<String>::new());
    assert_eq!(world.there.calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_could_not_be_told_says_why() {
    let world = world().await;
    let offline = ActError::Offline {
        machine: "dev-box".to_string(),
    };
    for (error, why) in [
        (offline, "dev-box is offline."),
        (ActError::Unknown, MAY_BE_DONE),
    ] {
        world.there.fail(move |_| Some(error.clone()));
        let told = call(&world, "L", "stop_worker", json!({"worker": "V"})).await;
        assert_eq!(told, Err(why.to_string()));
    }
}

#[tokio::test(start_paused = true)]
async fn the_workers_of_a_team_another_hub_runs_are_left_alone() {
    let team = json!({"hub": HUB_THERE, "held": false, "elsewhere": []});
    let here = [with("L", json!({ "team": team })), worker("W", "L")];
    let world = World::known(&here, &[]).await;
    for tool in ["stop_worker", "end_worker"] {
        let told = call(&world, "L", tool, json!({"worker": "W"})).await;
        assert_eq!(told, Err(TAKEN.to_string()));
    }
    assert_eq!(world.here.calls(), Vec::<String>::new());
}
