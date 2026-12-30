#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::live::*;
use common::{TestCore, connect, until};
use hub_agent_base::session::Answer;
use hub_base::stop::StopReason;
use hub_base::testing::START;
use hub_sessions::sessions::Sessions;
use serde_json::{Value, json};

const UPDATE: Option<StopReason> = Some(StopReason::Update);
const STOP_LIMIT: Duration = Duration::from_secs(4);

fn sessions(c: &TestCore) -> Arc<Sessions> {
    c.state().sessions.clone()
}

fn shut_down(c: &TestCore, reason: Option<StopReason>) {
    c.rt.block_on(sessions(c).shutdown(reason));
}

fn own(c: &TestCore, agent: &str, text: &str) -> String {
    c.rt.block_on(sessions(c).create(agent, &work_text(c), text))
        .unwrap()
        .id
}

fn each_with_its_own_id(rest: Value) -> Value {
    live(json!({ "agentSessionId": null }), rest)
}

fn core_running(rest: Value) -> (TestCore, String) {
    let c = core();
    write_script(&c, each_with_its_own_id(rest));
    let agent = add_agent(&c, None, "Work");
    (c, agent)
}

fn background(kind: &str) -> Value {
    ev(
        "background",
        json!({ "items": [background_item("b1", kind, false)] }),
    )
}

fn different_work() -> Value {
    json!({
        "prompts": [
            {"match": "#turn", "steps": [delay(1_000_000)]},
            {"match": "#question", "steps": [request("q1")]},
            {"match": "#schedule", "steps": [background("scheduled"), turn_done()]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
        "addPrompts": [{"read": "turn", "steps": [turn_done()]}],
    })
}

fn view(c: &TestCore, id: &str) -> Value {
    let mut all = list(c).into_iter();
    all.find(|session| session["id"] == id).unwrap()
}

fn wait_idle(c: &TestCore, id: &str) {
    wait_until("the end of its turn", || {
        let view = items(c, id);
        view["session"]["attention"] == "done" && view["turnRunning"] == false
    });
}

fn wait_asking(c: &TestCore, id: &str) {
    wait_until("its question", || view(c, id)["state"] == "waiting");
}

fn rows(c: &TestCore) -> Vec<Value> {
    let conn = c.db();
    let mut stmt = conn
        .prepare(
            "SELECT json_object('id', session_id, 'event', event, 'fromVersion', from_version,
                'writtenAt', written_at, 'taken', taken, 'stage', stage, 'goOn', go_on,
                'schedules', schedules, 'unsaid', unsaid, 'unanswered', unanswered,
                'extra', extra, 'unread', json(unread), 'mode', mode, 'model', model,
                'effort', effort, 'launch', launch, 'tools', tools)
             FROM session_returns ORDER BY session_id",
        )
        .unwrap();
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.map(|row| serde_json::from_str(&row.unwrap()).unwrap())
        .collect()
}

fn row(id: &str, changes: Value) -> Value {
    let mut row = json!({
        "id": id, "event": "update", "fromVersion": env!("CARGO_PKG_VERSION"),
        "writtenAt": START, "taken": 0, "stage": "return", "goOn": 0, "schedules": 0,
        "unsaid": 0, "unanswered": 0, "extra": null, "unread": [], "mode": "default",
        "model": "default", "effort": "low", "launch": null, "tools": null,
    });
    for (key, value) in changes.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

#[test]
fn a_plain_stop_brings_none_back() {
    let (mut c, agent) = core_running(different_work());
    let id = own(&c, &agent, "#turn");
    shut_down(&c, None);
    assert_eq!(rows(&c), Vec::<Value>::new());
    c.restart();
    assert_eq!(view(&c, &id)["state"], "ended");
}

#[test]
fn what_a_stop_writes_down() {
    let (c, agent) = core_running(different_work());
    let [asked, stopped_by_user] = ["#question 1", "#question 2"].map(|text| own(&c, &agent, text));
    let all = sessions(&c);
    for id in [&asked, &stopped_by_user] {
        wait_asking(&c, id);
    }
    c.rt.block_on(all.ask_to_stop());
    let request = items(&c, &asked)["pending"][0]["requestId"].clone();
    let allow = Answer::Option {
        option_id: "allow".to_string(),
    };
    c.rt.block_on(all.answer(&asked, request.as_str().unwrap(), allow))
        .unwrap();
    c.rt.block_on(all.interrupt(&stopped_by_user)).unwrap();
    for id in [&asked, &stopped_by_user] {
        wait_until("it to stop", || {
            let view = items(&c, id);
            view["queued"] == json!([]) && view["turnRunning"] == false
        });
    }

    let idle = own(&c, &agent, "hi");
    let turn = own(&c, &agent, "#turn");
    let question = own(&c, &agent, "#question 3");
    let schedule = own(&c, &agent, "#schedule");
    wait_idle(&c, &idle);
    wait_idle(&c, &schedule);
    wait_asking(&c, &question);
    wait_until("its turn", || view(&c, &turn)["turnRunning"] == true);

    let ending = own(&c, &agent, "hi");
    let mut script = different_work();
    script["close"] = json!({"exit": false});
    write_script(&c, each_with_its_own_id(script));
    c.rt.block_on(all.end(&ending)).unwrap();
    wait_until("it to be asked to end", || {
        call_names(&c).contains(&"close".to_string())
    });
    write_script(
        &c,
        live(json!({"hang": true}), json!({"close": {"exit": true}})),
    );
    let starts = call_names(&c)
        .iter()
        .filter(|call| *call == "start")
        .count();
    let (starting, agent_id, work) = (all.clone(), agent.clone(), work_text(&c));
    let new =
        c.rt.spawn(async move { starting.create(&agent_id, &work, "hi").await });
    wait_until("the start of the new one", || {
        call_names(&c)
            .iter()
            .filter(|call| *call == "start")
            .count()
            > starts
    });

    shut_down(&c, UPDATE);

    assert!(c.rt.block_on(new).unwrap().is_err());
    assert_eq!(
        rows(&c),
        [
            row(&asked, json!({"goOn": 1})),
            row(&stopped_by_user, json!({})),
            row(&idle, json!({})),
            row(&turn, json!({"goOn": 1})),
            row(&question, json!({"goOn": 1, "unanswered": 1})),
            row(&schedule, json!({"schedules": 1})),
        ]
    );
}

#[test]
fn a_session_being_resumed_is_written_down() {
    let (c, agent) = core_running(different_work());
    let id = own(&c, &agent, "hi");
    wait_idle(&c, &id);
    c.rt.block_on(sessions(&c).end(&id)).unwrap();
    wait_until("its end", || view(&c, &id)["state"] == "ended");
    write_script(&c, live(json!({"hang": true}), json!({})));
    let (all, again) = (sessions(&c), id.clone());
    let resumed = c.rt.spawn(async move { all.resume(&again, None).await });
    wait_until("its start", || view(&c, &id)["state"] == "running");

    shut_down(&c, Some(StopReason::Restart));

    assert!(c.rt.block_on(resumed).unwrap().is_err());
    let nothing_set = json!({"event": "restart", "mode": null, "model": null, "effort": null});
    assert_eq!(rows(&c), [row(&id, nothing_set)]);
    assert_eq!(view(&c, &id)["owner"], "self");
}

#[test]
fn a_kept_session_never_looks_ended() {
    let (c, agent) = core_running(different_work());
    let mine = own(&c, &agent, "#question");
    let of_another_hub = create(&c, &agent, "#turn")["id"].clone();
    wait_asking(&c, &mine);
    c.rt.block_on(sessions(&c).prompt(&mine, "read this", &[]))
        .unwrap();
    let mut socket = connect(&c);
    shut_down(&c, UPDATE);
    sessions(&c).publish("test.over", None, json!({}));

    let seen = until(&mut socket, |event| event["type"] == "test.over");
    let of_kept =
        |event: &&Value| event["session"] == mine.as_str() || event["session"] == of_another_hub;
    for event in seen.iter().filter(of_kept) {
        assert_ne!(event["data"]["state"], "ended", "{event}");
        let owner = event["data"].get("owner");
        assert!(owner.is_none_or(|owner| !owner.is_null()), "{event}");
        assert_ne!(event["type"], "session.prompt_dropped", "{event}");
    }
    assert_eq!(rows(&c).len(), 2);
    assert_eq!(rows(&c)[0]["unread"], json!([{"text": "read this"}]));
    for session in list(&c) {
        assert_eq!(session["state"], "running", "{session}");
        assert!(session["owner"].is_string(), "{session}");
    }
}

#[test]
fn a_list_that_cannot_be_written() {
    let (mut c, agent) = core_running(different_work());
    let id = own(&c, &agent, "hi");
    wait_idle(&c, &id);
    let other = c.db();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    shut_down(&c, UPDATE);
    let took = began.elapsed();
    other.execute_batch("COMMIT").unwrap();
    assert!(took < STOP_LIMIT, "{took:?}");
    let log = std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(
        log.contains("The open sessions will not come back after this stop"),
        "{log}"
    );
    let after_the_write = c.state().db.call(|_| Ok(()));
    c.rt.block_on(after_the_write).unwrap();
    assert_eq!(rows(&c), Vec::<Value>::new());
    c.restart();
    assert_eq!(view(&c, &id)["state"], "ended");
}
