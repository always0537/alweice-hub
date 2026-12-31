use hub_machines::messages::Sight;
use serde_json::{Value, json};

use super::*;
use crate::fake::{HERE, World, agent, view};
use crate::sight::TeamSight;

#[tokio::test(start_paused = true)]
async fn the_agents_of_every_machine_that_is_online_are_listed() {
    let world = World::known(&[view("L")], &[]).await;
    let mut signed_out = agent("A2", "Home");
    signed_out["status"] = json!("not_signed_in");
    let agents = [agent("A1", "Work"), signed_out, agent("A3", "Spent")];
    world.here.have_agents(&agents, Some("A1"));
    let quota = json!({"agentId": "A3", "paused": {"until": 9, "spending": false}});
    world.bus.publish("agent.quota", None, quota);
    world
        .wait("the quota", |live| live.paused(HERE, "A3").is_some())
        .await;
    let teams = world.teams(true);
    let sight = TeamSight(std::sync::Arc::downgrade(&teams));
    let list = async || match sight.call("L", "list_agents", &json!({})).await {
        Some(ToolOutcome::Ok(list)) => serde_json::from_str::<Value>(&list).unwrap(),
        other => panic!("{other:?}"),
    };
    let kind = "Codex CLI";
    let listed = |name: &str, default: bool, usable: bool| json!({"name": name, "kind": kind, "default": default, "usable": usable});
    let here = json!({"machine": "OFFICE-PC", "agents": [
        listed("Work", true, true),
        listed("Home", false, false),
        listed("Spent", false, false),
    ]});
    let there = json!({"machine": "dev-box", "agents": [listed("Work", true, true)]});
    assert_eq!(list().await, json!({"machines": [here, there]}));
    world.hubs.set_machine(false);
    assert_eq!(list().await, json!({"machines": [here]}));
}

#[tokio::test(start_paused = true)]
async fn without_teams_the_tool_is_not_known() {
    let world = World::known(&[view("L")], &[]).await;
    let teams = world.teams(false);
    let sight = TeamSight(std::sync::Arc::downgrade(&teams));
    assert_eq!(sight.call("L", "list_agents", &json!({})).await, None);
}
