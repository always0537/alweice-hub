use std::sync::Arc;
use std::time::Instant;

use hub_machines::self_update::UpdateResult;
use hub_machines::testing::remote::{Answer, Seen as Asked, serve};
use hub_machines::testing::rig::route_to;

use super::*;
use crate::rig::{Rig, row};
use crate::tools::tests::fake::{Here as Sessions, agents, session};

fn never_lists(_asked: &Asked, _before: usize) -> Answer {
    Answer::json(500, "{}")
}

fn in_session(machine: &str, session: &str) -> Target {
    Target {
        machine: machine.to_string(),
        machine_name: machine.to_string(),
        work: Work::Session(session.to_string()),
    }
}

fn with_agent(agent: &str) -> Target {
    Target {
        work: Work::Folder(InFolder {
            cwd: "/work".to_string(),
            agent_id: agent.to_string(),
            agent_name: "Claude".to_string(),
            model: None,
        }),
        ..in_session(LOCAL, "")
    }
}

fn here(cwd: &str) -> Look {
    Look::Here(Here {
        agent_id: "A1".to_string(),
        cwd: cwd.to_string(),
    })
}

fn gone(why: &str) -> Look {
    Look::Gone(why.to_string())
}

#[tokio::test]
async fn a_target_is_gone_only_if_what_was_read_lacks_it() {
    let rig = Rig::start().await;
    rig.teams.start(Arc::new(Sessions {
        sessions: vec![session("S", None)],
        agents: agents(&[("A1", "Claude")], None),
    }));
    let there = serve(never_lists).await;
    let machines = &rig.machines.machines;
    let route = route_to(there.port, &there.token);
    machines.connect_for_test(row("m1", "box"), route).await;
    let asleep = row("m2", "laptop");
    machines.connect_for_test(asleep, Route::Offline).await;
    until_read(&rig, LOCAL).await;
    for (target, expected) in [
        (in_session(LOCAL, "S"), here("/srv")),
        (in_session(LOCAL, "T"), gone("The conversation is gone.")),
        (with_agent("A1"), here("/work")),
        (with_agent("A9"), gone("The agent is gone.")),
        (in_session("m1", "S"), Look::NotReadYet),
        (in_session("m2", "S"), Look::Offline("laptop".to_string())),
        (in_session("m3", "S"), gone("The machine is gone.")),
    ] {
        let look = rig.schedules.this_hub().look(&target).await;
        assert_eq!(look, expected, "{target:?}");
    }
}

fn lists_a_worker(asked: &Asked, _before: usize) -> Answer {
    let body = match asked.path.as_str() {
        "/api/sessions" => json!({"sessions": [open_worker("W")], "seq": 1, "run": "r2"}),
        "/api/quotas" => json!({"quotas": [], "seq": 1}),
        _ => json!({}),
    };
    Answer::json(200, &body.to_string())
}

fn open_worker(id: &str) -> Value {
    let mut worker = session(id, Some("S"));
    worker["state"] = json!("running");
    worker
}

async fn until_read(rig: &Rig, machine: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !rig.teams.live().is_whole(machine) {
        assert!(Instant::now() < deadline, "{machine} was never read");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn workers_of_s(rig: &Rig) -> Option<Vec<String>> {
    let lead = Place::new(LOCAL, "S");
    let team = rig.schedules.this_hub().team(&lead).await?;
    Some(
        team.workers
            .into_iter()
            .map(|one| one.place.session)
            .collect(),
    )
}

#[tokio::test]
async fn a_machine_away_since_the_start_does_not_keep_a_team_unknown() {
    let rig = Rig::start().await;
    let machines = &rig.machines.machines;
    let asleep = row("m2", "laptop");
    machines.connect_for_test(asleep, Route::Offline).await;
    let last = json!({"sessions": [session("E", Some("S")), open_worker("V")], "seq": 1,
                      "run": "r1"});
    let keep = move |conn: &mut rusqlite::Connection| {
        let sql = "UPDATE machines SET sessions_cache = ?1 WHERE id = 'm2'";
        conn.execute(sql, [last.to_string()])
    };
    assert_eq!(rig.env.db.call(keep).await.unwrap(), 1);
    rig.teams.start(Arc::new(Sessions {
        sessions: vec![session("S", None)],
        agents: agents(&[("A1", "Claude")], None),
    }));
    until_read(&rig, LOCAL).await;
    let workers = workers_of_s(&rig).await;
    assert_eq!(workers, Some(vec!["E".to_string(), "V".to_string()]));
}

#[tokio::test]
async fn a_team_is_unknown_while_a_machine_of_its_workers_is_updated() {
    let rig = Rig::start().await;
    rig.teams.start(Arc::new(Sessions {
        sessions: vec![session("S", None)],
        agents: agents(&[("A1", "Claude")], None),
    }));
    let there = serve(lists_a_worker).await;
    let machines = &rig.machines.machines;
    let route = route_to(there.port, &there.token);
    machines.connect_for_test(row("m1", "box"), route).await;
    until_read(&rig, LOCAL).await;
    until_read(&rig, "m1").await;
    let known = Some(vec!["W".to_string()]);
    assert_eq!(workers_of_s(&rig).await, known);
    machines.put_update_for_test("m1", UpdateResult::PREPARING);
    assert_eq!(workers_of_s(&rig).await, None);
    machines.put_update_for_test("m1", UpdateResult::Canceled);
    assert_eq!(workers_of_s(&rig).await, known);
}
