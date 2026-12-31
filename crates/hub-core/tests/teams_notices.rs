#![cfg(feature = "test-hooks")]

mod common;

use common::live::{turn_done, wait_until, work_text};
use common::machines::hub_id;
use common::messages::{Hub, hub_with, id};
use common::push::{PushService, kind_and_session, turned_on};
use hub_agent::session::{Mail, MailFrom};
use hub_core::push_testing::TestBrowser;
use hub_core::sessions::Team;
use hub_teams::act::{LeadOfWorker, NewWorker, Task, TeamMail};
use hub_teams::acting::Place;
use hub_teams::session::Member;
use serde_json::{Value, json};
use ulid::Ulid;

struct Ship {
    hub: Hub,
    service: PushService,
    browser: TestBrowser,
    lead: Value,
}

impl Ship {
    fn new() -> Ship {
        let hub = hub_with(|c| c.teams = Some(true));
        let prompts = json!([
            {"match": "the task", "steps": []},
            {"steps": [turn_done()]},
        ]);
        let added = json!([{"steps": [turn_done()]}]);
        let rest = json!({"prompts": prompts, "addPrompts": added});
        hub.script(json!({}), rest, &[]);
        let service = PushService::start();
        let (_, browser) = turned_on(&hub.c, &service, "phone");
        let lead = hub.start("");
        let team = Team {
            hub: hub_id(&hub.c),
            held: false,
            elsewhere: Vec::new(),
        };
        let sessions = hub.c.sessions();
        let set = sessions.set_team(id(&lead), Some(team), None);
        hub.c.rt.block_on(set).unwrap();
        Ship {
            hub,
            service,
            browser,
            lead,
        }
    }

    fn boss(&self) -> MailFrom {
        MailFrom {
            session: id(&self.lead).to_string(),
            title: "Ship v1".to_string(),
            agent: "Work".to_string(),
            machine: "TEST-PC".to_string(),
        }
    }

    fn open_worker(&self) -> Value {
        let from = self.boss();
        let member = Member {
            session: from.session.clone(),
            hub: hub_id(&self.hub.c),
            title: from.title.clone(),
            machine: from.machine.clone(),
        };
        let worker = NewWorker {
            id: Ulid::new(),
            agent_id: self.hub.agent.clone(),
            cwd: work_text(&self.hub.c),
            lead: LeadOfWorker {
                member,
                agent: from.agent.clone(),
            },
            task: Task {
                from,
                text: "the task".to_string(),
            },
            title: None,
            model: None,
        };
        let teams = self.hub.c.teams();
        let opening = teams.acting().create("local", worker);
        let opened = self.hub.c.rt.block_on(opening).unwrap();
        self.hub.listed(&json!({ "id": opened.id }))
    }

    fn finish(&self, worker: &Value) {
        let mail = TeamMail {
            id: format!("m-{}", id(worker)),
            mail: Mail::new(self.boss(), "wrap up".to_string()),
            wake: true,
            start: false,
        };
        let teams = self.hub.c.teams();
        let at = Place::new("local", id(worker));
        let mailing = teams.acting().mail(&at, mail);
        self.hub.c.rt.block_on(mailing).unwrap();
        wait_until("the report", || {
            let worker = self.hub.listed(worker);
            worker["report"]["no"] == 1 && worker["turnRunning"] == false
        });
        let sessions = self.hub.c.sessions();
        let reading = sessions.read_report(id(worker), 1);
        self.hub.c.rt.block_on(reading).unwrap();
    }

    fn lead_takes_a_turn(&self) {
        let before = self.hub.given(&self.lead).len();
        let sent = self.hub.post(&self.lead, "prompts", r#"{"text": "go on"}"#);
        assert_eq!(sent.status, 202, "{}", sent.body);
        assert_eq!(self.hub.given(&self.lead).len(), before + 1);
        self.hub.turn(&self.lead, false);
    }

    fn next_push_is_of(&self, session: &Value) {
        let pushed = kind_and_session(&self.service.next(), &self.browser);
        assert_eq!(pushed, ("done".to_string(), id(session).to_string()));
    }

    fn nothing_was_pushed(&self) {
        let separator = self.hub.start("something else");
        self.next_push_is_of(&separator);
    }
}

#[test]
fn a_team_is_done_once() {
    let ship = Ship::new();
    let workers = [(); 3].map(|()| ship.open_worker());
    ship.lead_takes_a_turn();
    ship.nothing_was_pushed();
    for worker in &workers[..2] {
        ship.finish(worker);
        ship.lead_takes_a_turn();
        ship.nothing_was_pushed();
    }
    ship.finish(&workers[2]);
    ship.lead_takes_a_turn();
    ship.next_push_is_of(&ship.lead);
    ship.nothing_was_pushed();
}
