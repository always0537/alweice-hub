#![cfg(feature = "test-hooks")]

mod common;

use common::live::{create_body, wait_until, work_text};
use common::machines::{connect_hub, hub_id};
use common::messages::{Hub, hub_with, id};
use hub_agent::session::MailFrom;
use hub_teams::act::{LeadOfWorker, NewWorker, Task};
use hub_teams::acting::Place;
use hub_teams::session::{Member, Team};
use serde_json::{Value, json};
use ulid::Ulid;

const THERE: &str = "c";

fn with_teams() -> Hub {
    hub_with(|c| c.teams = Some(true))
}

fn open_lead(by: &Hub, there: &Hub) -> Value {
    let body = create_body(&there.agent, &work_text(&there.c), "long");
    let path = format!("/api/machines/{THERE}/api/sessions");
    let r = by.page("POST", &path, &body);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn open_worker(by: &Hub, there: &Hub, lead: &Value) -> Value {
    let member = Member {
        session: id(lead).to_string(),
        hub: hub_id(&there.c),
        title: "Ship v1".to_string(),
        machine: "TEST-PC".to_string(),
    };
    let from = MailFrom {
        session: member.session.clone(),
        title: member.title.clone(),
        agent: "Work".to_string(),
        machine: member.machine.clone(),
    };
    let worker = NewWorker {
        id: Ulid::new(),
        agent_id: there.agent.clone(),
        cwd: work_text(&there.c),
        lead: LeadOfWorker {
            member,
            agent: "Work".to_string(),
        },
        task: Task {
            from,
            text: "long".to_string(),
        },
        title: None,
        model: None,
    };
    let teams = by.c.teams();
    let opened = by.c.rt.block_on(teams.acting().create(THERE, worker));
    there.listed(&json!({ "id": opened.unwrap().id }))
}

fn run_team(by: &Hub, lead: &Value) {
    let team = Team {
        hub: hub_id(&by.c),
        held: false,
        elsewhere: Vec::new(),
    };
    let teams = by.c.teams();
    let at = Place::new(THERE, id(lead));
    let written = teams.acting().set_team(&at, Some(team), None);
    by.c.rt.block_on(written).unwrap();
}

fn owns(hub: &Hub, there: &Hub, session: &Value) -> bool {
    let machines = hub.c.machines();
    let launched = hub.c.rt.block_on(machines.own_sessions(&THERE.to_string()));
    let owner = there.listed(session)["owner"].take();
    launched.get(id(session)).map(String::as_str) == owner.as_str()
}

#[test]
fn the_whole_team_comes_over() {
    let (a, b, c) = (with_teams(), with_teams(), with_teams());
    connect_hub(&a.c, THERE, &c.c);
    connect_hub(&b.c, THERE, &c.c);
    let lead = open_lead(&a, &c);
    let team = [
        lead.clone(),
        open_worker(&a, &c, &lead),
        open_worker(&a, &c, &lead),
    ];
    run_team(&a, &lead);
    for session in &team {
        c.turn(session, true);
        assert!(owns(&a, &c, session) && !owns(&b, &c, session));
    }
    let live = b.c.teams();
    wait_until("the team to be seen", || {
        let seen = |session| live.live().get(&Place::new(THERE, id(session)));
        let is_run = seen(&lead).is_some_and(|lead| lead.session.team.is_some());
        is_run && team.iter().all(|session| seen(session).is_some())
    });
    let starts = c.starts();

    let body = json!({"session": {"machine": THERE, "id": id(&lead)}}).to_string();
    let r = b.page("POST", "/api/teams/take-over", &body);
    assert_eq!((r.status, r.json()), (200, json!({"failed": []})));
    assert_eq!(c.listed(&lead)["team"]["hub"], hub_id(&b.c));
    for session in &team {
        assert!(owns(&b, &c, session) && !owns(&a, &c, session));
        assert_eq!(c.listed(session)["turnRunning"], true);
        assert_eq!(c.given(session).len(), 1);
    }
    assert_eq!(c.starts(), starts);
}
