#![cfg(feature = "testing")]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::TestCore;
use common::live::*;
use common::quota::entry;
use hub_agent_base::session::{Answer, Folder, HubCommand, Item, Mail, MailFrom, split_mail};
use hub_base::clock::Clock;
use hub_base::testing::wait_until;
use hub_sessions::sessions::Sessions;
use serde_json::{Value, json};

fn sessions(c: &TestCore) -> Arc<Sessions> {
    c.state().sessions.clone()
}

fn start(c: &TestCore, agent: &str, text: &str) -> String {
    c.rt.block_on(sessions(c).create(agent, &work_text(c), text))
        .unwrap()
        .id
}

fn ask_to_stop(c: &TestCore) {
    c.rt.block_on(sessions(c).ask_to_stop());
}

fn go_on(c: &TestCore) {
    c.rt.block_on(sessions(c).go_on());
}

fn waiting(c: &TestCore) -> Value {
    json!(*sessions(c).waiting().borrow())
}

fn each_with_its_own_id(rest: Value) -> Value {
    live(json!({ "agentSessionId": null }), rest)
}

#[test]
fn who_still_works() {
    let (c, agent) = core_that_waits(NEVER);
    write_script(
        &c,
        each_with_its_own_id(json!({
            "prompts": [
                {"match": STOP, "error": {"kind": "rejected"}},
                {"match": "a turn", "steps": [delay(1_000_000)]},
                {"match": "a question", "steps": [request("q1")]},
                {"match": "a compaction", "steps": [
                    turn_done(),
                    ev("compact_started", json!({"trigger": "auto"})),
                ]},
                {"match": "a shell", "steps": [
                    background(&[background_item("b0", "shell", true), background_item("b1", "scheduled", false)]),
                    turn_done(),
                ]},
                {"steps": [turn_done()]},
            ],
            "answers": [{"steps": [turn_done()]}],
            "addPrompts": [
                {"match": STOP, "error": {"kind": "rejected"}},
                {"read": "never"},
            ],
            "commands": [{"error": {"kind": "exited"}}],
        })),
    );
    let turn = start(&c, &agent, "a turn");
    let question = start_busy(&c, &agent, "a question");
    let compaction = start(&c, &agent, "a compaction");
    let shell = start(&c, &agent, "a shell");
    let unread = start_busy(&c, &agent, "a question, then unread");
    let queued = start(&c, &agent, "queued");
    say(&c, &unread, "read this");
    answer(&c, &unread, "allow");
    wait_until("the turn", || items(&c, &turn)["turnRunning"] == true);
    for id in [&compaction, &shell, &unread, &queued] {
        wait_until("the end of its turn", || {
            let view = items(&c, id);
            view["turnRunning"] == false && view["session"]["attention"] == "done"
        });
    }
    wait_until("the compaction", || {
        let view = items(&c, &compaction);
        let last = view["items"].as_array().unwrap().last().cloned();
        last.unwrap()["type"] == "compaction"
    });
    let compact = HubCommand::Compact { instruction: None };
    c.rt.block_on(sessions(&c).command(&queued, compact))
        .unwrap();
    for id in [&unread, &queued] {
        let view = items(&c, id);
        assert_eq!(view["turnRunning"], false);
        assert_eq!(view["queued"].as_array().unwrap().len(), 1);
    }

    ask_to_stop(&c);

    let rows = [
        stays(&turn, "a turn", false, true, 0),
        stays(&question, "a question", true, true, 0),
        stays(&compaction, "a compaction", false, true, 0),
        stays(&shell, "a shell", false, false, 1),
        stays(&unread, "a question, then unread", false, true, 0),
        stays(&queued, "queued", false, true, 0),
    ];
    let want: Vec<Value> = rows.iter().map(|row| row[0].clone()).collect();
    assert_eq!(waiting(&c), json!(want));
}

#[test]
fn idle_ones_are_not_waited_for() {
    let (c, agent) = core_that_waits(NEVER);
    ask_to_stop(&c);
    assert_eq!(waiting(&c), json!([]));
    go_on(&c);
    write_script(
        &c,
        each_with_its_own_id(json!({"prompts": [
            {"match": "scheduled", "steps": [background(&[background_item("b1", "scheduled", false)]), turn_done()]},
            {"steps": [turn_done()]},
        ]})),
    );
    let scheduled = start(&c, &agent, "scheduled");
    let idle = start(&c, &agent, "idle");
    start(&c, &agent, "");
    for id in [&scheduled, &idle] {
        wait_until("the end of its turn", || {
            items(&c, id)["session"]["attention"] == "done" && items(&c, id)["turnRunning"] == false
        });
    }
    assert_eq!(
        items(&c, &scheduled)["session"]["background"][0]["kind"],
        "scheduled"
    );
    ask_to_stop(&c);
    assert_eq!(waiting(&c), json!([]));
}

fn background(items: &[Value]) -> Value {
    ev("background", json!({ "items": items }))
}

const STOP: &str = r#""event":"stop""#;
const NEVER: Duration = Duration::from_secs(3600);
const SOON: Duration = Duration::from_millis(300);

fn core_that_waits(stopped_after: Duration) -> (TestCore, String) {
    let c = core_with(|c| c.hooks_mut().stopped_after = Some(stopped_after));
    write_script(&c, each_with_its_own_id(stoppable()));
    let agent = add_agent(&c, None, "Work");
    (c, agent)
}

fn stoppable() -> Value {
    json!({
            "prompts": [
                {"match": "#busy", "steps": [request("q1")]},
                {"match": "#shell", "steps": [
    background(&[background_item("b0", "shell", true)]),
                    request("q1"),
                ]},
                {"steps": [turn_done()]},
            ],
            "answers": [
                {"match": "allow", "steps": [turn_done()]},
                {"steps": [ev("exited", json!({"reason": "gone"}))]},
            ],
            "addPrompts": [
                {"match": STOP, "read": "turn", "steps": [turn_done()]},
                {},
            ],
            "stopTask": [{"steps": [background(&[])]}],
        })
}

fn answer(c: &TestCore, id: &str, option: &str) {
    let answer = Answer::Option {
        option_id: option.into(),
    };
    let request = items(c, id)["pending"][0]["requestId"].clone();
    c.rt.block_on(sessions(c).answer(id, request.as_str().unwrap(), answer))
        .unwrap();
}

fn say(c: &TestCore, id: &str, text: &str) {
    c.rt.block_on(sessions(c).prompt(id, text, &[])).unwrap();
}

fn start_busy(c: &TestCore, agent: &str, text: &str) -> String {
    let id = start(c, agent, text);
    wait_until("its question", || {
        items(c, &id)["pending"][0]["requestId"].is_string()
    });
    id
}

fn told(c: &TestCore, id: &str) -> Vec<String> {
    let session = items(c, id)["session"]["agentSessionId"].clone();
    calls(c)
        .iter()
        .filter(|call| call["agentSessionId"] == session)
        .filter(|call| call["call"] == "prompt" || call["call"] == "add_prompt")
        .map(|call| {
            let text = call["text"].as_str().unwrap();
            match split_mail(text) {
                Some(mail) => match mail.hub {
                    Some(news) => json!(news)["event"].as_str().unwrap().to_string(),
                    None => mail.text,
                },
                None => text.to_string(),
            }
        })
        .collect()
}

fn wait_told(c: &TestCore, id: &str, want: &[&str]) {
    wait_until("what the agent was told", || {
        told(c, id).len() >= want.len()
    });
    assert_eq!(told(c, id), want);
}

fn waited_ids(c: &TestCore) -> Vec<String> {
    let id = |one: &Value| one["id"].as_str().unwrap().to_string();
    waiting(c).as_array().unwrap().iter().map(id).collect()
}

fn wait_for_ids(c: &TestCore, want: &[&str]) {
    wait_until("the sessions waited for", || waited_ids(c) == want);
}

fn changes(c: &TestCore) -> Arc<Mutex<Vec<Value>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut waiting = sessions(c).waiting();
    let changes = seen.clone();
    c.rt.spawn(async move {
        while waiting.changed().await.is_ok() {
            changes.lock().unwrap().push(json!(*waiting.borrow()));
        }
    });
    seen
}

fn stays(id: &str, title: &str, needs_you: bool, turn: bool, background: usize) -> Value {
    json!([{"id": id, "title": title, "agent": "Work",
            "needsYou": needs_you, "turn": turn, "background": background}])
}

#[test]
fn only_working_agents_are_asked() {
    let (c, agent) = core_that_waits(NEVER);
    let own = start_busy(&c, &agent, "#busy own");
    let of_another_hub = create(&c, &agent, "#busy elsewhere");
    assert_ne!(of_another_hub["owner"], "self");
    let of_another_hub = of_another_hub["id"].as_str().unwrap().to_string();
    let idle = start(&c, &agent, "idle");
    wait_until("both to work and one to idle", || {
        items(&c, &of_another_hub)["pending"][0]["requestId"].is_string()
            && items(&c, &idle)["turnRunning"] == false
            && told(&c, &idle) == ["idle"]
    });

    ask_to_stop(&c);

    assert_eq!(waited_ids(&c), [own.as_str(), of_another_hub.as_str()]);
    wait_told(&c, &own, &["#busy own", "stop"]);
    wait_told(&c, &of_another_hub, &["#busy elsewhere", "stop"]);
    say(&c, &idle, "later");
    wait_told(&c, &idle, &["idle", "later"]);
}

#[test]
fn an_agent_leaves_once_it_stopped() {
    let (c, agent) = core_that_waits(SOON);
    let id = start_busy(&c, &agent, "#shell");
    let other = start_busy(&c, &agent, "#busy");
    let seen = changes(&c);
    ask_to_stop(&c);
    wait_told(&c, &id, &["#shell", "stop"]);
    assert_eq!(items(&c, &id)["queued"][0]["mail"]["hub"]["event"], "stop");
    assert_eq!(waited_ids(&c), [id.as_str(), other.as_str()]);

    answer(&c, &id, "allow");
    wait_until("the end of the turn that read it", || {
        waiting(&c)[0] == stays(&id, "#shell", false, false, 1)[0]
    });
    answer(&c, &other, "allow");
    wait_for_ids(&c, &[&id]);
    assert_eq!(waiting(&c), stays(&id, "#shell", false, false, 1));

    c.rt.block_on(sessions(&c).stop_task(&id, "b0")).unwrap();
    wait_for_ids(&c, &[]);
    let of_it: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|list| list[0].clone())
        .filter(|first| first["id"] == id.as_str())
        .collect();
    assert_eq!(of_it[0], stays(&id, "#shell", true, true, 1)[0]);
}

#[test]
fn a_dropped_stop_is_not_sent_again() {
    let (c, agent) = core_that_waits(SOON);
    let mut script = stoppable();
    script["answers"] = json!([{"steps": [
        turn_done(),
        ev("prompt_dropped", json!({"promptId": "p2", "reason": null})),
    ]}]);
    script["addPrompts"] = json!([{"read": "never"}]);
    write_script(&c, each_with_its_own_id(script));
    let id = start_busy(&c, &agent, "#busy");
    ask_to_stop(&c);
    wait_told(&c, &id, &["#busy", "stop"]);
    answer(&c, &id, "allow");
    wait_for_ids(&c, &[]);
    let dropped = items(&c, &id)["items"].as_array().unwrap().last().cloned();
    let dropped = dropped.unwrap();
    assert_eq!(dropped["mail"]["hub"]["event"], "stop");
    assert_eq!(dropped["sent"], false);
    say(&c, &id, "later");
    wait_told(&c, &id, &["#busy", "stop", "later"]);
}

#[test]
fn none_comes_back() {
    let (c, agent) = core_that_waits(SOON);
    let id = start_busy(&c, &agent, "#busy");
    ask_to_stop(&c);
    wait_told(&c, &id, &["#busy", "stop"]);
    answer(&c, &id, "allow");
    wait_for_ids(&c, &[]);
    let seen = changes(&c);

    say(&c, &id, "#busy again");
    let new = start_busy(&c, &agent, "#busy new");
    for id in [&id, &new] {
        wait_until("its question", || {
            items(&c, id)["session"]["state"] == "waiting"
        });
        assert_eq!(waiting(&c), json!([]));
    }
    answer(&c, &id, "allow");
    wait_until("the end of its turn", || {
        items(&c, &id)["turnRunning"] == false
    });
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn ended_ones_leave() {
    let (c, agent) = core_that_waits(NEVER);
    let ended = start_busy(&c, &agent, "#busy ended");
    let deleted = start_busy(&c, &agent, "#busy deleted");
    let exited = start_busy(&c, &agent, "#busy exited");
    ask_to_stop(&c);
    assert_eq!(waited_ids(&c), [&*ended, &*deleted, &*exited]);
    let all = sessions(&c);
    c.rt.block_on(all.end(&ended)).unwrap();
    assert_eq!(waited_ids(&c), [&*deleted, &*exited]);
    c.rt.block_on(all.delete(&deleted)).unwrap();
    assert_eq!(waited_ids(&c), [&*exited]);
    answer(&c, &exited, "deny");
    wait_for_ids(&c, &[]);
}

#[test]
fn asking_twice_asks_once() {
    let (c, agent) = core_that_waits(NEVER);
    let id = start_busy(&c, &agent, "#busy");
    let all = sessions(&c);
    c.rt.block_on(async {
        tokio::join!(all.ask_to_stop(), all.ask_to_stop());
        all.ask_to_stop().await;
    });
    assert_eq!(waited_ids(&c), [id.as_str()]);
    say(&c, &id, "later");
    wait_told(&c, &id, &["#busy", "stop", "later"]);

    go_on(&c);
    ask_to_stop(&c);
    assert_eq!(waited_ids(&c), [id.as_str()]);
    wait_told(&c, &id, &["#busy", "stop", "later", "not_updated", "stop"]);
}

#[test]
fn a_stop_of_the_user_is_remembered() {
    let (c, agent) = core_that_waits(NEVER);
    let [written_to, mailed, left_alone] =
        ["#busy 1", "#busy 2", "#busy 3"].map(|text| start_busy(&c, &agent, text));
    ask_to_stop(&c);
    let all = sessions(&c);
    let mut still = vec![written_to.clone(), mailed.clone(), left_alone.clone()];
    for id in [&written_to, &mailed, &left_alone] {
        wait_until("the stop", || told(&c, id).len() == 2);
        c.rt.block_on(all.interrupt(id)).unwrap();
        still.retain(|other| other != id);
        assert_eq!(waited_ids(&c), still);
    }

    say(&c, &written_to, "go on");
    let from = MailFrom {
        session: "01MB".into(),
        title: "Release".into(),
        agent: "Codex".into(),
        machine: "OFFICE-PC".into(),
    };
    c.rt.block_on(all.deliver(&mailed, Mail::new(from, "go on")))
        .unwrap();
    go_on(&c);

    wait_told(
        &c,
        &written_to,
        &["#busy 1", "stop", "go on", "not_updated"],
    );
    wait_told(&c, &mailed, &["#busy 2", "stop", "go on", "not_updated"]);
    say(&c, &left_alone, "later");
    wait_told(&c, &left_alone, &["#busy 3", "stop", "later"]);
}

#[test]
fn they_are_told_to_go_on() {
    let (c, agent) = core_that_waits(SOON);
    let [stopped, busy, stopped_by_user, ended] =
        ["#busy 1", "#busy 2", "#busy 3", "#busy 4"].map(|text| start_busy(&c, &agent, text));
    let all = sessions(&c);
    ask_to_stop(&c);
    for id in [&stopped, &busy, &stopped_by_user, &ended] {
        wait_until("the stop", || told(&c, id).len() == 2);
    }
    answer(&c, &stopped, "allow");
    c.rt.block_on(all.interrupt(&stopped_by_user)).unwrap();
    c.rt.block_on(all.end(&ended)).unwrap();
    wait_for_ids(&c, &[&busy]);

    go_on(&c);
    assert_eq!(waiting(&c), json!([]));
    wait_told(&c, &stopped, &["#busy 1", "stop", "not_updated"]);
    wait_told(&c, &busy, &["#busy 2", "stop", "not_updated"]);

    go_on(&c);
    say(&c, &stopped, "later");
    wait_told(&c, &stopped, &["#busy 1", "stop", "not_updated", "later"]);
    say(&c, &stopped_by_user, "later");
    wait_told(&c, &stopped_by_user, &["#busy 3", "stop", "later"]);
    wait_until("the end of the ended one", || {
        items(&c, &ended)["session"]["state"] == "ended"
    });
    assert_eq!(told(&c, &ended), ["#busy 4", "stop"]);
}

#[test]
fn a_hub_mail_looks_the_same_read_again() {
    let (c, agent) = core_that_waits(NEVER);
    write_script(&c, live(json!({}), stoppable()));
    let id = start_busy(&c, &agent, "#busy");
    ask_to_stop(&c);
    wait_told(&c, &id, &["#busy", "stop"]);
    answer(&c, &id, "allow");
    let hub_mail = || {
        let view = items(&c, &id);
        let mut all = view["items"].as_array().unwrap().iter();
        all.find(|item| item["mail"]["kind"] == "hub").cloned()
    };
    wait_until("it to be read", || hub_mail().is_some());
    let live_one = hub_mail().unwrap();
    assert_eq!(live_one["mail"]["from"]["machine"], "TEST-PC");
    assert_eq!(live_one["text"], "");
    assert_eq!(items(&c, &id)["session"]["title"], "#busy");

    let of_the_agent = calls(&c)
        .iter()
        .find(|call| call["call"] == "add_prompt")
        .map(|call| call["text"].as_str().unwrap().to_string());
    let mut folder = Folder::new();
    folder.push_user(&of_the_agent.unwrap(), true);
    let recorded: Vec<Item> = folder.items();
    let mut script = live(json!({}), stoppable());
    script["history"] = json!({ AS: {"items": recorded} });
    write_script(&c, script);
    c.rt.block_on(sessions(&c).end(&id)).unwrap();
    wait_until("its end", || items(&c, &id)["session"]["state"] == "ended");
    assert_eq!(hub_mail(), Some(live_one));
}

#[test]
fn a_hub_mail_does_not_name_a_session() {
    let (c, agent) = core_that_waits(NEVER);
    let mut script = stoppable();
    script["start"] = json!({"events": [background(&[background_item("b0", "shell", true)])]});
    write_script(&c, each_with_its_own_id(script));
    let id = start(&c, &agent, "");
    wait_until("its shell", || {
        items(&c, &id)["session"]["background"][0]["kind"] == "shell"
    });
    ask_to_stop(&c);
    wait_told(&c, &id, &["stop"]);
    say(&c, &id, "Fix login");
    assert_eq!(items(&c, &id)["session"]["title"], "Fix login");
}

#[test]
fn one_held_back_is_not_told_to_go_on() {
    let (c, agent) = core_that_waits(SOON);
    let id = start_busy(&c, &agent, "#busy");
    ask_to_stop(&c);
    wait_told(&c, &id, &["#busy", "stop"]);
    answer(&c, &id, "allow");
    wait_for_ids(&c, &[]);

    let full = ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": 9600,
                            "resetsAt": c.clock.now() + 3600}],
               "extra": {"available": true, "spendingUntil": null}}),
    );
    write_script(&c, each_with_its_own_id(on_prompt(json!([full]))));
    start(&c, &agent, "fill");
    wait_until("the pause", || {
        entry(&c, &agent).is_some_and(|quota| quota.get("paused").is_some())
    });

    go_on(&c);

    assert_eq!(told(&c, &id), ["#busy", "stop"]);
    let log = std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(log.contains(&format!("Session {id} was not told NotUpdated")));
}
