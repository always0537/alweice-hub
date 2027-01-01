#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::{call_names, ev, turn_done, wait_until, work_text};
use common::messages::{Hub, hub_with, id};
use common::quota::entry;
use hub_core::clock::Clock;
use serde_json::{Value, json};

const TASK: &str = "Run the daily-work skill.";

fn hub() -> Hub {
    hub_with(|c| c.schedules_look = Some(Duration::from_millis(20)))
}

impl Hub {
    fn schedule_every_minute(&self, by: &Value) {
        let args = json!({"name": "Daily work", "task": TASK, "cron": "* * * * *",
                          "folder": work_text(&self.c), "agent": "Work"});
        self.tool(by, "create_schedule", args).unwrap();
    }

    fn schedule(&self) -> Value {
        let listed = self.page("GET", "/api/schedules", "");
        assert_eq!(listed.status, 200, "{}", listed.body);
        listed.json()["schedules"][0].take()
    }

    fn sessions(&self) -> Vec<Value> {
        common::live::list(&self.c)
    }

    fn prompts(&self) -> usize {
        let names = call_names(&self.c);
        names.iter().filter(|name| name.contains("prompt")).count()
    }
}

#[test]
fn a_schedule_runs_and_ends_by_itself() {
    let hub = hub();
    let by = hub.start("hi");
    hub.schedule_every_minute(&by);
    hub.c.clock.advance(60);
    wait_until("the run to be done", || {
        hub.schedule()["lastRun"]["state"] == "done"
    });
    let sessions = hub.sessions();
    let opened: Vec<&Value> = sessions
        .iter()
        .filter(|one| one["id"] != by["id"])
        .collect();
    assert_eq!(opened.len(), 1);
    let opened = opened[0];
    assert_eq!(hub.schedule()["lastRun"]["session"], opened["id"]);
    let given = hub.given(opened);
    assert!(given.len() == 1 && given[0].1.contains(TASK), "{given:?}");
    wait_until("the session to end", || {
        hub.listed(opened)["state"] == "ended"
    });
    assert_eq!(hub.listed(&by)["state"], "running", "{}", id(&by));
}

#[test]
fn a_schedule_waits_for_the_quota() {
    let hub = hub();
    let resets_at = hub.c.clock.now() + 3600;
    let full = ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": resets_at}],
               "extra": {"available": true, "spendingUntil": null}}),
    );
    let prompts = json!([{"match": "fill", "steps": [full]}, {"steps": [turn_done()]}]);
    hub.script(json!({}), json!({ "prompts": prompts }), &[]);
    let by = hub.start("hi");
    let filled = hub.start("fill");
    wait_until("the pause", || {
        entry(&hub.c, &hub.agent).is_some_and(|entry| entry.get("paused").is_some())
            && hub.listed(&filled)["state"] == "ended"
    });
    hub.schedule_every_minute(&by);
    let before = (hub.starts(), hub.prompts(), hub.sessions().len());
    hub.c.clock.advance(60);
    wait_until("the quota to hold it up", || {
        hub.schedule()["now"] == "quota"
    });
    assert_eq!(hub.schedule()["lastRun"]["state"], "not_run");
    let after = (hub.starts(), hub.prompts(), hub.sessions().len());
    assert_eq!(after, before);
}
