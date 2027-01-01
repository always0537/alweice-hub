#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::{call_names, ev, turn_done, wait_until, work_text};
use common::machines::connect_hub;
use common::messages::{Hub, hub_with, id};
use common::quota::entry;
use hub_core::clock::Clock;
use serde_json::{Value, json};

const TASK: &str = "Run the daily-work skill.";
const REPORT: &str = "report_schedule_run";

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
    let once = json!([{"id": "allow", "label": "Allow", "role": "once"}]);
    let asked = json!({"requestId": "q1", "kind": "permission", "title": "git push",
                       "body": null, "options": once});
    let rules = json!({
        "prompts": [
            {"match": TASK, "steps": [ev("request", asked)]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
    });
    hub.script(json!({}), rules, &[]);
    let by = hub.start("hi");
    hub.schedule_every_minute(&by);
    hub.c.clock.advance(60);
    wait_until("the run to have started", || {
        hub.schedule()["lastRun"]["state"] == "started"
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
    assert!(given[0].1.contains(REPORT), "{given:?}");

    wait_until("the turn to wait", || {
        hub.listed(opened)["state"] == "waiting"
    });
    let report = json!({"result": "done", "summary": "Two reviews are answered."});
    let told = hub.tool(opened, REPORT, report);
    let noted = "Noted. This session is closed when your turn ends.";
    assert_eq!(told, Ok(noted.to_string()));
    let last = hub.schedule()["lastRun"].take();
    assert_eq!(last["state"], "done");
    assert_eq!(last["why"], "Two reviews are answered.");
    assert_eq!(hub.listed(opened)["state"], "waiting");

    let items = hub.page("GET", &format!("/api/sessions/{}/items", id(opened)), "");
    let request = items.json()["pending"][0]["requestId"].take();
    let request = format!("requests/{}", request.as_str().expect("a request"));
    let answered = hub.post(opened, &request, r#"{"optionId": "allow"}"#);
    assert_eq!(answered.status, 204, "{}", answered.body);
    wait_until("the session to end", || {
        hub.listed(opened)["state"] == "ended"
    });
    assert_eq!(hub.listed(&by)["state"], "running");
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

#[test]
fn a_schedule_waits_for_its_machine_and_runs_once_it_is_back() {
    let no_ssh = || ("no-ssh".into(), "no-ssh-keygen".into());
    let mut a = hub_with(|c| {
        c.schedules_look = Some(Duration::from_millis(20));
        c.ssh_programs = Some(no_ssh());
    });
    let b = hub_with(|_| {});
    connect_hub(&a.c, "b", &b.c);
    let by = a.start("hi");
    let machines = a.page("GET", "/api/machines", "").json();
    let args = json!({"name": "Daily work", "task": TASK, "cron": "* * * * *",
                      "machine": machines["machines"][0]["name"], "folder": work_text(&b.c),
                      "agent": "Work"});
    a.tool(&by, "create_schedule", args).unwrap();

    a.c.restart();
    a.cookie = common::sign_in(&a.c);
    a.c.clock.advance(60);
    wait_until("the schedule to wait", || {
        let schedule = a.schedule();
        schedule["now"] == "offline" && schedule["lastRun"]["state"] == "not_run"
    });
    assert_eq!(a.schedule()["paused"], Value::Null);
    assert!(b.sessions().is_empty());

    connect_hub(&a.c, "b", &b.c);
    wait_until("the run to have started", || {
        a.schedule()["lastRun"]["state"] == "started"
    });
    let opened = b.sessions();
    assert_eq!(opened.len(), 1);
    assert_eq!(a.schedule()["lastRun"]["session"], opened[0]["id"]);
    assert_eq!(a.schedule()["now"], Value::Null);
}
