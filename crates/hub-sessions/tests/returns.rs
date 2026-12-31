#![cfg(feature = "testing")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::live::*;
use common::{INSTALLING, JSON, Resp, TestCore, connect, until};
use hub_agent_base::session::{Answer, HubCommand, Mail, MailFrom, split_mail};
use hub_base::stop::StopReason;
use hub_base::testing::START;
use hub_sessions::sessions::{Caller, MailState, NO_RETURN_FILE, Sessions, TeamMail};
use serde_json::{Value, json};

const LAUNCH: &str = "x-alweice-launch";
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

fn remember(c: &TestCore, mut script: Value, special: &[(&str, Value)]) {
    let conn = c.db();
    let mut stmt = conn
        .prepare("SELECT id, agent_session_id FROM sessions")
        .unwrap();
    let ids = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let mut history = BTreeMap::new();
    for (id, session) in ids.map(Result::<(String, String), _>::unwrap) {
        let special = special.iter().find(|(of, _)| *of == id);
        let said = json!({"items": [{"type": "user", "text": "earlier", "sent": true}]});
        history.insert(session, special.map_or(said, |(_, entry)| entry.clone()));
    }
    script["history"] = json!(history);
    write_script(c, script);
}

fn restart_for(c: &mut TestCore, reason: StopReason, special: &[(&str, Value)]) {
    shut_down(c, Some(reason));
    remember(c, each_with_its_own_id(different_work()), special);
    c.restart();
}

fn install_file(c: &TestCore) -> PathBuf {
    c.data_dir().join(INSTALLING)
}

fn wait_back(c: &TestCore, id: &str) {
    wait_until("its return", || view(c, id)["returning"] == false);
    assert_eq!(view(c, id)["state"], "running");
}

fn resumed(c: &TestCore) -> Vec<String> {
    let calls = calls(c).into_iter().filter(|call| call["call"] == "start");
    calls
        .filter_map(|call| call["resume"].as_str().map(str::to_string))
        .collect()
}

struct OfAnotherHub {
    id: String,
    launch: String,
    owner: Value,
}

impl OfAnotherHub {
    fn start(c: &TestCore, agent: &str, text: &str) -> OfAnotherHub {
        let body = create_body(agent, &work_text(c), text);
        let r = send(c, "POST", "/api/sessions", Some(&body));
        assert_eq!(r.status, 201, "{}", r.body);
        let (id, launch) = r.header(LAUNCH).unwrap().split_once(':').unwrap();
        OfAnotherHub {
            id: id.to_string(),
            launch: launch.to_string(),
            owner: r.json()["owner"].clone(),
        }
    }

    fn say(&self, c: &TestCore, text: &str) -> Resp {
        let bearer = c.bearer();
        let headers = [("Authorization", &*bearer), (LAUNCH, &self.launch), JSON];
        let path = format!("/api/sessions/{}/prompts", self.id);
        c.req(
            "POST",
            &path,
            &headers,
            Some(&json!({"text": text}).to_string()),
        )
    }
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

#[test]
fn the_first_list_has_them_with_their_owner() {
    let (mut c, agent) = core_running(different_work());
    let mine = own(&c, &agent, "hi");
    let elsewhere = OfAnotherHub::start(&c, &agent, "hi");
    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);

    let first = list(&c);
    assert_eq!(first.len(), 2);
    for (id, owner) in [(&mine, json!("self")), (&elsewhere.id, elsewhere.owner)] {
        let session = first.iter().find(|session| session["id"] == id.as_str());
        let session = session.unwrap();
        assert_eq!(session["returning"], true);
        assert_eq!(session["state"], "running");
        assert_eq!(session["owner"], owner);
    }
}

#[test]
fn they_come_back() {
    let (mut c, agent) = core_running(different_work());
    let mine = own(&c, &agent, "hi");
    let elsewhere = OfAnotherHub::start(&c, &agent, "hi");
    wait_idle(&c, &elsewhere.id);
    restart_for(&mut c, StopReason::Update, &[]);

    for id in [&mine, &elsewhere.id] {
        wait_back(&c, id);
        let session = view(&c, id)["agentSessionId"].clone();
        assert!(resumed(&c).iter().any(|resume| session == resume.as_str()));
    }
    wait_until("the rows to go", || rows(&c).is_empty());
    let r = elsewhere.say(&c, "still here?");
    assert_eq!(r.status, 202, "{}", r.body);
}

#[test]
fn which_ones_come_back() {
    let (mut c, agent) = core_running(different_work());
    let [good, taken, held] = ["1", "2", "3"].map(|text| own(&c, &agent, text));
    shut_down(&c, UPDATE);
    remember(&c, each_with_its_own_id(different_work()), &[]);
    c.stop();
    let conn = c.db();
    conn.execute(
        "UPDATE session_returns SET taken = 1 WHERE session_id = ?1",
        [&taken],
    )
    .unwrap();
    conn.execute(
        "UPDATE session_returns SET stage = 'held' WHERE session_id = ?1",
        [&held],
    )
    .unwrap();
    drop(conn);
    c.clock.advance(600);
    c.restart();
    assert_eq!(view(&c, &taken)["state"], "ended");
    assert_eq!(view(&c, &held)["state"], "ended");
    wait_back(&c, &good);
    wait_until("the rows to go", || rows(&c).is_empty());

    shut_down(&c, UPDATE);
    assert_eq!(rows(&c).len(), 1);
    c.clock.advance(601);
    c.restart();
    assert_eq!(view(&c, &good)["state"], "ended");
    assert_eq!(rows(&c), Vec::<Value>::new());

    c.rt.block_on(sessions(&c).resume(&good, None)).unwrap();
    shut_down(&c, UPDATE);
    let no_return = c.data_dir().join(NO_RETURN_FILE);
    fs::write(&no_return, "").unwrap();
    c.restart();
    assert_eq!(view(&c, &good)["state"], "ended");
    assert_eq!(rows(&c), Vec::<Value>::new());
    assert!(!no_return.exists());
}

#[test]
fn it_waits_for_the_install() {
    let (mut c, agent) = core_running(different_work());
    let id = own(&c, &agent, "hi");
    wait_idle(&c, &id);
    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);
    wait_until("it to look at the install twice", || {
        fs::metadata(install_file(&c)).unwrap().len() >= 2
    });
    assert_eq!(resumed(&c), Vec::<String>::new());
    assert_eq!(view(&c, &id)["returning"], true);
    fs::remove_file(install_file(&c)).unwrap();
    wait_back(&c, &id);

    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Restart, &[]);
    wait_back(&c, &id);
    assert_eq!(fs::metadata(install_file(&c)).unwrap().len(), 0);
}

fn six(c: &TestCore, agent: &str) -> Vec<String> {
    let ids: Vec<String> = (0..6).map(|n| own(c, agent, &format!("{n}"))).collect();
    ids.iter().for_each(|id| wait_idle(c, id));
    ids.into_iter().rev().collect()
}

#[test]
fn four_at_a_time() {
    let hang = || json!({"hang": true});
    let (mut c, agent) = core_running(different_work());
    let ids = six(&c, &agent);
    let hanging: Vec<_> = ids.iter().map(|id| (id.as_str(), hang())).collect();
    restart_for(&mut c, StopReason::Update, &hanging);
    wait_until("four starts", || resumed(&c).len() >= 4);
    own(&c, &agent, "a new one");
    assert_eq!(resumed(&c).len(), 4);
    drop(c);

    let (mut c, agent) = core_running(different_work());
    let ids = six(&c, &agent);
    let (slow, quick) = ids.split_at(3);
    let hanging: Vec<_> = slow.iter().map(|id| (id.as_str(), hang())).collect();
    restart_for(&mut c, StopReason::Update, &hanging);
    quick.iter().for_each(|id| wait_back(&c, id));
    for id in slow {
        assert_eq!(view(&c, id)["returning"], true);
    }
}

#[test]
fn one_that_fails_holds_up_no_other() {
    let (mut c, agent) = core_running(different_work());
    let signed_out = c.home().join(".claude-two");
    fs::create_dir(&signed_out).unwrap();
    fs::write(signed_out.join(".credentials.json"), "").unwrap();
    let other_agent = add_agent(&c, Some(&signed_out.display().to_string()), "Two");
    let gone = c.dir.path().join("gone");
    fs::create_dir(&gone).unwrap();

    let broken = own(&c, &agent, "hi");
    let unusable = own(&c, &other_agent, "hi");
    let homeless =
        c.rt.block_on(sessions(&c).create(&agent, &gone.display().to_string(), "hi"))
            .unwrap()
            .id;
    let fine = own(&c, &agent, "hi");
    for id in [&broken, &unusable, &homeless, &fine] {
        wait_idle(&c, id);
        c.rt.block_on(sessions(&c).mark_seen(id)).unwrap();
    }
    let error = json!({"error": {"kind": "spawn", "message": "boom"}});
    shut_down(&c, UPDATE);
    remember(
        &c,
        each_with_its_own_id(different_work()),
        &[(&broken, error)],
    );
    c.stop();
    fs::remove_file(signed_out.join(".credentials.json")).unwrap();
    fs::remove_dir(&gone).unwrap();
    c.restart();

    wait_back(&c, &fine);
    for (id, reason) in [
        (&broken, "Couldn't start the CLI: boom".to_string()),
        (&unusable, String::new()),
        (
            &homeless,
            format!("{} doesn't exist or isn't a folder.", gone.display()),
        ),
    ] {
        wait_until("it to be given up", || view(&c, id)["state"] == "ended");
        let session = view(&c, id);
        assert_eq!(session["returning"], false);
        assert_eq!(session["attention"], Value::Null);
        let told = session["exitReason"].as_str().unwrap();
        if id == &unusable {
            assert_eq!(session["agentHint"], told);
        } else {
            assert_eq!(told, reason);
        }
    }
    wait_until("the rows to go", || rows(&c).is_empty());
    remember(&c, each_with_its_own_id(different_work()), &[]);
    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{broken}/resume"),
        Some("{}"),
    );
    assert_eq!(r.status, 200, "{}", r.body);
}

fn say(c: &TestCore, id: &str, text: &str) -> String {
    c.rt.block_on(sessions(c).prompt(id, text, &[])).unwrap()
}

fn on_their_way(texts: &[&str]) -> (TestCore, String, Vec<String>) {
    let (mut c, agent) = core_running(different_work());
    let ids: Vec<String> = texts.iter().map(|text| own(&c, &agent, text)).collect();
    ids.iter().for_each(|id| wait_idle(&c, id));
    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);
    (c, agent, ids)
}

fn let_them_come(c: &TestCore) {
    fs::remove_file(install_file(c)).unwrap();
}

fn user_texts(view: &Value) -> Vec<(String, bool)> {
    let items = view["items"].as_array().unwrap().iter();
    let of_user = items.filter(|item| item["type"] == "user");
    of_user
        .map(|item| {
            let text = item["text"].as_str().unwrap().to_string();
            (text, item["sent"] != false)
        })
        .collect()
}

fn texts(of: &[(&str, bool)]) -> Vec<(String, bool)> {
    of.iter()
        .map(|(text, sent)| ((*text).to_string(), *sent))
        .collect()
}

fn owner_and_state(session: &Value) -> [&Value; 3] {
    [&session["state"], &session["returning"], &session["owner"]]
}

#[test]
fn talking_to_one_on_its_way() {
    let (mut c, agent, ids) = on_their_way(&["1", "2", "3", "4"]);
    let [talked_to, resumed_too, ended, deleted] = &ids[..] else {
        unreachable!()
    };
    let earlier = texts(&[("earlier", true)]);
    assert_eq!(user_texts(&items(&c, talked_to)), earlier);

    let mut socket = connect(&c);
    let queue_id = say(&c, talked_to, "are you there?");
    let opened = items(&c, talked_to);
    assert_eq!(
        opened["queued"],
        json!([{"queueId": queue_id, "text": "are you there?"}])
    );
    assert_eq!(user_texts(&opened), earlier);
    assert_eq!(opened["session"]["returning"], true);

    c.rt.block_on(sessions(&c).end(ended)).unwrap();
    assert_eq!(
        owner_and_state(&view_of(&c, ended)),
        [&json!("ended"), &json!(false), &Value::Null]
    );
    c.rt.block_on(sessions(&c).delete(deleted)).unwrap();
    assert!(
        list(&c)
            .iter()
            .all(|session| session["id"] != deleted.as_str())
    );
    assert_eq!(rows(&c).len(), 2);

    let (all, id) = (sessions(&c), resumed_too.clone());
    let resuming = c.rt.spawn(async move { all.resume(&id, None).await });
    let_them_come(&c);
    let again = c.rt.block_on(resuming).unwrap().unwrap();
    wait_back(&c, talked_to);
    wait_back(&c, resumed_too);
    let session = view(&c, resumed_too)["agentSessionId"].clone();
    assert_eq!(session, again.agent_session_id);
    let starts = resumed(&c);
    assert_eq!(starts.len(), 2);
    assert_eq!(
        starts
            .iter()
            .filter(|start| session == start.as_str())
            .count(),
        1
    );
    until(&mut socket, |event| {
        event["type"] == "session.user_message" && event["data"]["queueId"] == queue_id.as_str()
    });
    wait_until("the message to be read", || {
        let read = texts(&[("earlier", true), ("are you there?", true)]);
        user_texts(&items(&c, talked_to)) == read
    });
    assert_ne!(say(&c, talked_to, "and now?"), queue_id);

    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);
    let r = send(&c, "DELETE", &format!("/api/agents/{agent}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(list(&c), Vec::<Value>::new());
    assert_eq!(rows(&c), Vec::<Value>::new());
}

fn view_of(c: &TestCore, id: &str) -> Value {
    items(c, id)["session"].clone()
}

#[test]
fn a_message_to_one_that_does_not_come_back() {
    let (c, _, ids) = on_their_way(&["1"]);
    let id = &ids[0];
    let mut socket = connect(&c);
    let queue_id = say(&c, id, "are you there?");
    let boom = json!({"error": {"kind": "spawn", "message": "boom"}});
    remember(&c, each_with_its_own_id(different_work()), &[(id, boom)]);
    let_them_come(&c);
    let seen = until(&mut socket, |event| event["data"]["state"] == "ended");
    let dropped = seen
        .iter()
        .find(|event| event["type"] == "session.prompt_dropped");
    assert_eq!(dropped.unwrap()["data"]["queueId"], queue_id.as_str());
    remember(&c, each_with_its_own_id(different_work()), &[]);
    let not_sent = texts(&[("earlier", true), ("are you there?", false)]);
    assert_eq!(user_texts(&items(&c, id)), not_sent);
}

#[test]
fn stopped_again_on_the_way() {
    let (mut c, agent) = core_running(different_work());
    let id = own(&c, &agent, "#question");
    wait_asking(&c, &id);
    say(&c, &id, "unread");
    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);
    say(&c, &id, "sent on the way");
    c.base_hooks_mut().version = Some("9.9.9".to_string());
    c.clock.advance(60);

    shut_down(&c, Some(StopReason::Restart));
    let kept = json!({
        "event": "restart", "writtenAt": START + 60, "goOn": 1, "unanswered": 1,
        "unread": [{"text": "unread"}, {"text": "sent on the way"}],
    });
    assert_eq!(rows(&c), [row(&id, kept.clone())]);
    let session = view(&c, &id);
    let [state, returning, owner] = owner_and_state(&session);
    assert_eq!(
        (state, returning, owner),
        (&json!("running"), &json!(true), &json!("self"))
    );
    c.restart();
    wait_back(&c, &id);

    restart_for(&mut c, StopReason::Update, &[]);
    assert_eq!(view(&c, &id)["returning"], true);
    shut_down(&c, None);
    c.restart();
    assert_eq!(view(&c, &id)["state"], "ended");
    assert_eq!(rows(&c), Vec::<Value>::new());
}

fn with_start(mut script: Value, start: Value) -> Value {
    for (key, value) in start.as_object().unwrap() {
        script["live"]["start"][key] = value.clone();
    }
    script
}

fn three_modes() -> Value {
    json!([
        {"id": "default", "name": "Ask"},
        {"id": "plan", "name": "Plan"},
        {"id": "auto", "name": "Auto"},
    ])
}

fn planning(c: &TestCore, agent: &str) -> String {
    let id = own(c, agent, "#question");
    wait_asking(c, &id);
    let all = sessions(c);
    c.rt.block_on(async {
        all.set_mode(&id, "plan").await.unwrap();
        all.set_model(&id, "fast").await.unwrap();
        all.set_effort(&id, "high").await.unwrap();
    });
    wait_until("the effort", || items(c, &id)["effort"] == "high");
    say(c, &id, "read this");
    id
}

fn restart_with(c: &mut TestCore, script: Value) {
    shut_down(c, UPDATE);
    remember(c, script, &[]);
    c.restart();
}

fn calls_after_the_return(c: &TestCore) -> Vec<Value> {
    let calls = calls(c);
    let back = calls.iter().rposition(|call| call["resume"].is_string());
    calls[back.unwrap() + 1..].to_vec()
}

fn wait_read(c: &TestCore, id: &str, text: &str) {
    wait_until("the message to be read", || {
        user_texts(&items(c, id)).contains(&(text.to_string(), true))
    });
}

#[test]
fn the_settings_come_first() {
    let (mut c, agent) = core_running(different_work());
    let id = planning(&c, &agent);
    fs::write(install_file(&c), "").unwrap();
    let start = json!({"modes": three_modes(), "mode": "auto"});
    restart_with(
        &mut c,
        with_start(each_with_its_own_id(different_work()), start),
    );
    say(&c, &id, "sent on the way");
    let_them_come(&c);
    wait_back(&c, &id);
    wait_read(&c, &id, "sent on the way");

    let calls = calls_after_the_return(&c);
    let what: Vec<&str> = calls
        .iter()
        .map(|call| call["call"].as_str().unwrap())
        .collect();
    assert_eq!(what[..3], ["set_mode", "set_model", "set_effort"]);
    assert!(what.contains(&"prompt"), "{what:?}");
    assert_eq!(calls[0]["mode"], "plan");
    assert_eq!(calls[1]["model"], "fast");
    assert_eq!(calls[2]["effort"], "high");
    assert_eq!(view(&c, &id)["returnNotes"], json!([]));
    let opened = items(&c, &id);
    assert_eq!(opened["mode"], "plan");
    assert_eq!(opened["model"], "fast");
    assert_eq!(opened["effort"], "high");
}

#[test]
fn without_its_mode_it_is_not_told_to_go_on() {
    let not_offered = json!([{"id": "default", "name": "Ask"}]);
    let refuses = json!({"setMode": {"reply": "reject", "message": "not now"}});
    for (start, rest, name, why) in [
        (
            json!({"modes": not_offered}),
            json!({}),
            "plan",
            "Not offered now",
        ),
        (json!({}), refuses, "Plan", "not now"),
    ] {
        let (mut c, agent) = core_running(different_work());
        let id = planning(&c, &agent);
        let mut script = with_start(each_with_its_own_id(different_work()), start);
        for (key, value) in rest.as_object().unwrap() {
            script["live"][key] = value.clone();
        }
        restart_with(&mut c, script);
        wait_back(&c, &id);
        let notes = json!([{"kind": "mode", "name": name, "why": why}]);
        assert_eq!(view(&c, &id)["returnNotes"], notes);
        wait_until("the row to go", || rows(&c).is_empty());
        assert_eq!(told(&c, &id), ["read this"]);
    }
}

#[test]
fn without_its_model_it_goes_on() {
    let (mut c, agent) = core_running(different_work());
    let id = planning(&c, &agent);
    let mut script = with_start(
        each_with_its_own_id(different_work()),
        json!({"models": [{"id": "default", "name": "Default"}]}),
    );
    script["live"]["setEffort"] = json!({"reply": "reject", "message": "not now"});
    restart_with(&mut c, script);
    wait_back(&c, &id);
    let notes = json!([
        {"kind": "model", "name": "fast", "why": "Not offered now"},
        {"kind": "effort", "name": "High", "why": "not now"},
    ]);
    assert_eq!(view(&c, &id)["returnNotes"], notes);
    wait_until("the row to go", || rows(&c).is_empty());
    let go_on = news("not_updated", json!({"unanswered": true}));
    assert_eq!(told(&c, &id), ["read this".to_string(), go_on]);
    assert_eq!(view(&c, &id)["returnNotes"], notes);

    let mut socket = connect(&c);
    say(&c, &id, "go on then");
    assert_eq!(view(&c, &id)["returnNotes"], json!([]));
    until(&mut socket, |event| {
        event["type"] == "session.updated" && event["data"]["returnNotes"] == json!([])
    });

    let mut script = each_with_its_own_id(different_work());
    script["live"]["setMode"] = json!({"reply": "reject", "message": "not now"});
    restart_with(&mut c, script);
    wait_back(&c, &id);
    assert_eq!(view(&c, &id)["returnNotes"][0]["kind"], "mode");
    c.rt.block_on(sessions(&c).end(&id)).unwrap();
    wait_until("its end", || view(&c, &id)["state"] == "ended");
    assert_eq!(view(&c, &id)["returnNotes"], json!([]));
}

fn news(event: &str, changes: Value) -> String {
    let mut news = json!({"event": event, "schedules": false, "unanswered": false});
    for (key, value) in changes.as_object().unwrap() {
        news[key] = value.clone();
    }
    news.to_string()
}

fn said_in(call: &Value) -> Option<String> {
    let text = match call["call"].as_str()? {
        "prompt" | "add_prompt" => call["text"].as_str()?,
        "command" => return Some(format!("/{}", call["name"].as_str()?)),
        _ => return None,
    };
    Some(match split_mail(text) {
        Some(Mail {
            hub: Some(news), ..
        }) => json!(news).to_string(),
        Some(mail) => format!("mail: {}", mail.text),
        None => text.to_string(),
    })
}

fn told(c: &TestCore, id: &str) -> Vec<String> {
    let session = view(c, id)["agentSessionId"].clone();
    let calls = calls(c);
    let start = calls.iter().rposition(|call| call["resume"] == session);
    let after = calls[start.unwrap()..].iter();
    after
        .filter(|call| call["agentSessionId"] == session)
        .filter_map(said_in)
        .collect()
}

fn keep_picture(c: &TestCore, digit: &str) -> String {
    let dir = c.data_dir().join("attachments");
    fs::create_dir_all(&dir).unwrap();
    let id = format!("{}.png", digit.repeat(64));
    fs::write(dir.join(&id), "a picture").unwrap();
    id
}

#[test]
fn unread_ones_come_after_a_restart() {
    let (mut c, agent) = core_running(different_work());
    let [kept, gone] = ["a", "b"].map(|digit| keep_picture(&c, digit));
    let id = own(&c, &agent, "#question");
    wait_asking(&c, &id);
    let all = sessions(&c);
    let from = MailFrom {
        session: "01MB".to_string(),
        title: "Release".to_string(),
        agent: "Codex".to_string(),
        machine: "OFFICE-PC".to_string(),
    };
    c.rt.block_on(async {
        all.prompt(&id, "look", std::slice::from_ref(&kept))
            .await
            .unwrap();
        let compact = HubCommand::Compact {
            instruction: Some("keep it short".to_string()),
        };
        all.command(&id, compact).await.unwrap();
        all.deliver(&id, Mail::new(from, "a mail")).await.unwrap();
        all.prompt(&id, "and this", std::slice::from_ref(&gone))
            .await
            .unwrap();
        all.ask_to_stop().await;
    });
    wait_until("the stop", || {
        items(&c, &id)["queued"].as_array().unwrap().len() == 5
    });
    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);
    let waiting = items(&c, &id)["queued"].clone();
    let texts_of = |queued: &Value| -> Vec<String> {
        let queued = queued.as_array().unwrap().iter();
        queued
            .map(|one| one["text"].as_str().unwrap().to_string())
            .collect()
    };
    let unread = ["look", "/compact keep it short", "a mail", "and this"];
    assert_eq!(texts_of(&waiting), unread);
    say(&c, &id, "sent on the way");
    fs::remove_file(c.data_dir().join("attachments").join(&gone)).unwrap();

    let mut socket = connect(&c);
    let_them_come(&c);
    let seen = until(&mut socket, |event| {
        event["type"] == "session.user_message" && event["data"]["text"] == "/compact keep it short"
    });
    let told = told(&c, &id);
    assert!(told[0].starts_with("look"), "{told:?}");
    let go_on = news("not_updated", json!({"unanswered": true}));
    assert_eq!(
        told[1..],
        ["mail: a mail", &*go_on, "sent on the way", "/compact"]
    );
    let first = calls_after_the_return(&c)
        .into_iter()
        .find(|call| call["call"] == "prompt");
    assert_eq!(first.unwrap()["pictures"][0]["mediaType"], "image/png");
    let dropped = seen
        .iter()
        .find(|event| event["type"] == "session.prompt_dropped");
    let dropped = &dropped.unwrap()["data"];
    assert_eq!(dropped["queueId"], waiting[3]["queueId"]);
    assert_eq!(
        dropped["reason"],
        "A picture is no longer there. Add it again."
    );
    let shown = user_texts(&items(&c, &id));
    assert!(
        shown.contains(&("and this".to_string(), false)),
        "{shown:?}"
    );
}

#[test]
fn who_is_told_to_go_on() {
    let mut work = different_work();
    let prompts = work["prompts"].as_array_mut().unwrap();
    let schedule = json!([background("scheduled"), delay(1_000_000)]);
    prompts.insert(0, json!({"match": "#both", "steps": schedule}));
    let (mut c, agent) = core_running(work);
    let [asked, stopped_by_user, written_to] =
        ["#question 1", "#question 2", "#question 3"].map(|text| own(&c, &agent, text));
    for id in [&asked, &stopped_by_user, &written_to] {
        wait_asking(&c, id);
    }
    let all = sessions(&c);
    c.rt.block_on(all.ask_to_stop());
    for id in [&asked, &stopped_by_user, &written_to] {
        c.rt.block_on(async {
            if id == &asked {
                let request = all.items(id).await.unwrap().pending[0].request_id.clone();
                let option_id = "allow".to_string();
                let allow = Answer::Option { option_id };
                all.answer(id, &request, allow).await.unwrap();
            } else {
                all.interrupt(id).await.unwrap();
            }
        });
        wait_until("it to stop", || {
            let view = items(&c, id);
            view["queued"] == json!([]) && view["turnRunning"] == false
        });
    }
    say(&c, &written_to, "one more thing");
    wait_idle(&c, &written_to);

    let idle = own(&c, &agent, "hi");
    let turn = own(&c, &agent, "#turn");
    let schedule = own(&c, &agent, "#schedule");
    let both = own(&c, &agent, "#both");
    wait_idle(&c, &idle);
    wait_idle(&c, &schedule);
    wait_until("its turn", || view(&c, &turn)["turnRunning"] == true);
    wait_until("its schedule", || {
        view(&c, &both)["background"][0]["kind"] == "scheduled"
    });

    restart_for(&mut c, StopReason::Restart, &[]);
    wait_until("the rows to go", || rows(&c).is_empty());
    let go_on = news("restarted", json!({}));
    let schedules = news("restarted", json!({"schedules": true, "idle": true}));
    let go_on_with_schedules = news("restarted", json!({"schedules": true}));
    for (id, want) in [
        (&asked, vec![go_on.clone()]),
        (&stopped_by_user, vec![]),
        (&written_to, vec![go_on.clone()]),
        (&idle, vec![]),
        (&turn, vec![go_on]),
        (&schedule, vec![schedules]),
        (&both, vec![go_on_with_schedules]),
    ] {
        assert_eq!(told(&c, id), want, "{}", view(&c, id)["title"]);
    }
}

#[test]
fn what_happened_is_told() {
    let version = env!("CARGO_PKG_VERSION").to_string();
    for (reason, new_version, event, changes) in [
        (StopReason::Restart, "9.9.9", "restarted", json!({})),
        (
            StopReason::Update,
            "9.9.9",
            "updated",
            json!({"version": "9.9.9"}),
        ),
        (StopReason::Update, &version, "not_updated", json!({})),
    ] {
        let (mut c, agent) = core_running(different_work());
        let id = own(&c, &agent, "#question");
        wait_asking(&c, &id);
        let mut socket = connect(&c);
        shut_down(&c, Some(reason));
        sessions(&c).publish("test.over", None, json!({}));
        let seen = until(&mut socket, |event| event["type"] == "test.over");
        let mut closed = seen
            .iter()
            .filter(|event| event["type"] == "session.request_closed");
        assert_eq!(closed.next().unwrap()["data"]["outcome"], "cancelled");

        remember(&c, each_with_its_own_id(different_work()), &[]);
        c.base_hooks_mut().version = Some(new_version.to_string());
        c.restart();
        wait_until("the row to go", || rows(&c).is_empty());
        let mut want = json!({"unanswered": true});
        for (key, value) in changes.as_object().unwrap() {
            want[key] = value.clone();
        }
        assert_eq!(told(&c, &id), [news(event, want)]);
    }
}

#[test]
fn one_read_while_stopping_is_not_given_again() {
    let mut work = different_work();
    work["prompts"] = json!([{"steps": []}]);
    work["addPrompts"] = json!([
        {"match": "commit it", "read": "turn", "steps": [turn_done()]},
        {"read": "never"},
    ]);
    work["close"] = json!({"exit": false, "steps": [turn_done()]});
    let (mut c, agent) = core_running(work);
    let id = own(&c, &agent, "work");
    wait_until("its turn", || view(&c, &id)["turnRunning"] == true);
    say(&c, &id, "commit it");
    say(&c, &id, "never read");
    let mut socket = connect(&c);
    shut_down(&c, UPDATE);
    sessions(&c).publish("test.over", None, json!({}));
    let seen = until(&mut socket, |event| event["type"] == "test.over");
    let read = |event: &Value| {
        event["type"] == "session.user_message" && event["data"]["text"] == "commit it"
    };
    assert!(seen.iter().any(read));
    assert_eq!(rows(&c)[0]["unread"], json!([{"text": "never read"}]));

    remember(&c, each_with_its_own_id(different_work()), &[]);
    c.restart();
    wait_until("the row to go", || rows(&c).is_empty());
    let go_on = news("not_updated", json!({}));
    assert_eq!(told(&c, &id), ["never read".to_string(), go_on]);
}

fn stop_while_the_database_waits(c: &TestCore, locked: &rusqlite::Connection) {
    stop_and_meanwhile(c, locked, || {});
}

fn stop_and_meanwhile(c: &TestCore, locked: &rusqlite::Connection, meanwhile: impl FnOnce()) {
    let all = sessions(c);
    let mut stopping = all.stopping();
    let stopped = c.rt.spawn(async move { all.shutdown(UPDATE).await });
    c.rt.block_on(stopping.wait_for(|stopping| *stopping))
        .unwrap();
    meanwhile();
    locked.execute_batch("COMMIT").unwrap();
    c.rt.block_on(stopped).unwrap();
}

fn lock(c: &TestCore) -> rusqlite::Connection {
    let conn = c.db();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn
}

#[test]
fn one_read_right_before_the_stop_is_not_given_again() {
    let mut work = different_work();
    work["answers"] = json!([]);
    work["addPrompts"] = json!([{}]);
    let (c, agent) = core_running(work);
    let id = own(&c, &agent, "#question");
    wait_asking(&c, &id);
    say(&c, &id, "commit it");
    let request = items(&c, &id)["pending"][0]["requestId"].clone();
    let mut socket = connect(&c);
    let locked = lock(&c);
    let option_id = "allow".to_string();
    let allow = Answer::Option { option_id };
    c.rt.block_on(sessions(&c).answer(&id, request.as_str().unwrap(), allow))
        .unwrap();
    until(&mut socket, |event| {
        event["type"] == "session.user_message" && event["data"]["text"] == "commit it"
    });
    stop_while_the_database_waits(&c, &locked);
    assert_eq!(rows(&c), [row(&id, json!({"goOn": 1}))]);
}

#[test]
fn one_on_its_way_to_the_agent_comes_after_the_restart() {
    let (c, agent) = core_running(different_work());
    let id = own(&c, &agent, "hi");
    wait_idle(&c, &id);
    let mut socket = connect(&c);
    let locked = lock(&c);
    let (all, to) = (sessions(&c), id.clone());
    let said =
        c.rt.spawn(async move { all.prompt(&to, "do it", &[]).await });
    until(&mut socket, |event| {
        event["type"] == "session.prompt_queued" && event["data"]["text"] == "do it"
    });
    stop_while_the_database_waits(&c, &locked);
    c.rt.block_on(said).unwrap().unwrap();
    let unread = json!([{"text": "do it"}]);
    assert_eq!(rows(&c), [row(&id, json!({"goOn": 1, "unread": unread}))]);
    assert!(calls(&c).iter().all(|call| call["text"] != "do it"));
}

#[test]
fn stopped_again_while_they_are_given_back() {
    let (mut c, agent) = core_running(different_work());
    let id = own(&c, &agent, "#question");
    wait_asking(&c, &id);
    say(&c, &id, "first");
    say(&c, &id, "second");
    fs::write(install_file(&c), "").unwrap();
    restart_for(&mut c, StopReason::Update, &[]);
    let mut socket = connect(&c);
    let locked = lock(&c);
    let_them_come(&c);
    until(&mut socket, |event| {
        event["type"] == "session.updated" && event["data"]["returning"] == false
    });
    stop_while_the_database_waits(&c, &locked);
    assert_eq!(told(&c, &id), Vec::<String>::new());
    let kept = &rows(&c)[0];
    assert_eq!(
        kept["unread"],
        json!([{"text": "first"}, {"text": "second"}])
    );
    assert_eq!(kept["goOn"], 1);
    assert_eq!(kept["unanswered"], 1);
}

#[test]
fn a_command_cancelled_while_stopping_does_not_run_later() {
    let (c, agent) = core_running(different_work());
    let id = own(&c, &agent, "#question");
    wait_asking(&c, &id);
    let compact = HubCommand::Compact { instruction: None };
    let all = sessions(&c);
    let queue_id = c.rt.block_on(all.command(&id, compact)).unwrap();
    let locked = lock(&c);
    stop_and_meanwhile(&c, &locked, || {
        c.rt.block_on(all.cancel_queued(&id, &queue_id)).unwrap();
    });
    let kept = &rows(&c)[0];
    assert_eq!(kept["id"], id);
    assert_eq!(kept["unread"], json!([]));
}

#[test]
fn a_letter_of_the_team_waits_where_the_team_keeps_it() {
    let (mut c, agent) = core_running(different_work());
    let id = own(&c, &agent, "#question");
    wait_asking(&c, &id);
    say(&c, &id, "typed");
    let from = MailFrom {
        session: "01W1".to_string(),
        title: "Tests".to_string(),
        agent: "Work".to_string(),
        machine: "TEST-PC".to_string(),
    };
    let letter = TeamMail {
        id: "m1".to_string(),
        mail: Mail::new(from, "from the team"),
        wake: true,
        start: false,
    };
    let sent = sessions(&c);
    let (status, _) = c.rt.block_on(sent.team_mail(&id, letter, Caller::Here));
    assert_eq!(status.unwrap().state, MailState::Waiting);

    restart_for(&mut c, StopReason::Update, &[]);
    wait_until("the row to go", || rows(&c).is_empty());
    let after = calls_after_the_return(&c);
    let texts: Vec<&str> = after
        .iter()
        .filter_map(|call| call["text"].as_str())
        .collect();
    let with_letter = |text: &&&str| text.contains("from the team");
    assert_eq!(texts.iter().filter(with_letter).count(), 1, "{texts:?}");
    assert!(texts[0].ends_with("typed"), "{texts:?}");
    let left: i64 = c
        .db()
        .query_row("SELECT COUNT(*) FROM team_mail", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn stopped_again_without_its_mode_it_still_wants_it() {
    let (mut c, agent) = core_running(different_work());
    let id = planning(&c, &agent);
    let mut refuses = each_with_its_own_id(different_work());
    refuses["live"]["setMode"] = json!({"reply": "reject", "message": "not now"});
    fs::write(install_file(&c), "").unwrap();
    restart_with(&mut c, refuses.clone());
    let mut socket = connect(&c);
    let locked = lock(&c);
    let_them_come(&c);
    until(&mut socket, |event| {
        event["type"] == "session.updated" && event["data"]["returning"] == false
    });
    stop_while_the_database_waits(&c, &locked);
    let kept = &rows(&c)[0];
    assert_eq!(kept["mode"], "plan");
    assert_eq!(kept["goOn"], 1);

    remember(&c, refuses, &[]);
    c.restart();
    wait_until("the row to go", || rows(&c).is_empty());
    assert_eq!(told(&c, &id), ["read this"]);
    assert_eq!(view(&c, &id)["returnNotes"][0]["kind"], "mode");
}
