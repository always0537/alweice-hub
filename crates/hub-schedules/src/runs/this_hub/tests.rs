use std::sync::Arc;
use std::time::Instant;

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

fn away(machine: &str, runs_another_version: bool) -> Look {
    Look::Offline(Away {
        machine: machine.to_string(),
        runs_another_version,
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
        ..Sessions::default()
    }));
    let there = serve(never_lists).await;
    let machines = &rig.machines.machines;
    let route = route_to(there.port, &there.token);
    machines.connect_for_test(row("m1", "box"), route).await;
    let asleep = row("m2", "laptop");
    machines.connect_for_test(asleep, Route::Offline).await;
    let other_version = row("m4", "old-box");
    machines
        .connect_for_test(other_version, Route::Incompatible)
        .await;
    until_read(&rig, LOCAL).await;
    for (target, expected) in [
        (in_session(LOCAL, "S"), here("/srv")),
        (in_session(LOCAL, "T"), gone("The conversation is gone.")),
        (with_agent("A1"), here("/work")),
        (with_agent("A9"), gone("The agent is gone.")),
        (in_session("m1", "S"), Look::NotReadYet),
        (in_session("m2", "S"), away("laptop", false)),
        (in_session("m4", "S"), away("old-box", true)),
        (in_session("m3", "S"), gone("The machine is gone.")),
    ] {
        let look = rig.schedules.this_hub().look(&target).await;
        assert_eq!(look, expected, "{target:?}");
    }
}

async fn until_read(rig: &Rig, machine: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !rig.teams.live().is_whole(machine) {
        assert!(Instant::now() < deadline, "{machine} was never read");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
