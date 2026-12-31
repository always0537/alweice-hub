use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent_base::session::script::ScriptCall;
use hub_agent_base::session::{Answer, HubCommand, Mail, MailFrom, split_mail};
use hub_base::log::Log;
use hub_base::stop::StopReason;
use hub_base::store::BUSY_TIMEOUT;
use hub_live::tool::{Approved, Asker, Called, Decision, ToolDef, ToolSource};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{NO_RETURN_FILE, Returning, Settings, Unfinished, table};
use crate::agent_mcp::AgentMcp;
use crate::sessions::live::tests::{
    background, live, ready_now, request, subscribe, sync, turn_done, until,
};
use crate::sessions::tests::{Fixture, S1, S2, S3, START};
use crate::sessions::{
    Caller, Launch, MailState, SessionError, SessionState, SessionView, Sessions, TeamMail,
};

mod quota;
mod workers;

const S4: &str = "44444444-4444-4444-4444-444444444444";
const S5: &str = "55555555-5555-5555-5555-555555555555";
const S6: &str = "66666666-6666-6666-6666-666666666666";
const BEFORE: &str = "1.0.0";
const NOW: &str = "2.0.0";
const STOP_LIMIT: Duration = Duration::from_secs(4);
const UPDATE: Option<StopReason> = Some(StopReason::Update);
const RESTART: Option<StopReason> = Some(StopReason::Restart);

async fn wait(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..20_000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn wait_while_time_stands(what: &str, mut check: impl FnMut() -> bool) {
    let limit = std::time::Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(
            std::time::Instant::now() < limit,
            "timed out waiting for {what}"
        );
        tokio::task::yield_now().await;
    }
}

fn different_work() -> Value {
    let schedule = json!([{"id": "b1", "kind": "scheduled", "description": "Later",
                           "startedAt": 1, "stoppable": false}]);
    json!({
        "prompts": [
            {"match": "#turn", "steps": []},
            {"match": "#question", "steps": [request("q1")]},
            {"match": "#schedule", "steps": [background(schedule), turn_done()]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
        "addPrompts": [{"read": "turn", "steps": [turn_done()]}],
    })
}

fn of_new_ones(rest: Value) -> Value {
    live(json!({"agentSessionId": null}), rest)
}

fn with(mut script: Value, part: &str, changes: Value) -> Value {
    for (key, value) in changes.as_object().unwrap() {
        script["live"][part][key] = value.clone();
    }
    script
}

fn remember(fx: &Fixture, mut script: Value, special: &[(&str, Value)]) {
    let mut history = BTreeMap::new();
    for (_, _, session, ..) in fx.rows() {
        let special = special.iter().find(|(of, _)| *of == session);
        let earlier = json!({"items": [{"type": "user", "text": "earlier"}]});
        let entry = special.map_or(earlier, |(_, entry)| entry.clone());
        history.insert(session, entry);
    }
    script["history"] = json!(history);
    fx.write_script(script);
}

fn row(changes: Value) -> Value {
    let mut row = json!({
        "event": "update", "fromVersion": BEFORE, "writtenAt": START, "taken": 0,
        "stage": "return", "goOn": 0, "schedules": 0, "unsaid": 0, "unanswered": 0,
        "extra": null, "unread": [], "mode": "default", "model": "default", "effort": "low",
        "launch": null, "tools": null,
    });
    for (key, value) in changes.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

fn rows(fx: &Fixture) -> BTreeMap<String, Value> {
    let conn = fx.conn();
    let mut stmt = conn
        .prepare(
            "SELECT session_id, json_object('event', event, 'fromVersion', from_version,
                'writtenAt', written_at, 'taken', taken, 'stage', stage, 'goOn', go_on,
                'schedules', schedules, 'unsaid', unsaid, 'unanswered', unanswered,
                'extra', extra, 'unread', json(unread), 'mode', mode, 'model', model,
                'effort', effort, 'launch', launch, 'tools', tools)
             FROM session_returns",
        )
        .unwrap();
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)));
    rows.unwrap()
        .map(Result::unwrap)
        .map(|(id, row)| (id, serde_json::from_str(&row).unwrap()))
        .collect()
}

fn add_return(fx: &Fixture, id: &str, changes: Value) {
    let row = row(changes);
    fx.conn()
        .execute(
            "INSERT INTO session_returns
                (session_id, event, from_version, written_at, taken, stage, go_on, schedules,
                 unanswered, unread, mode, model, effort, launch, tools, unsaid, extra)
             SELECT ?1, r ->> 'event', r ->> 'fromVersion', r ->> 'writtenAt', r ->> 'taken',
                r ->> 'stage', r ->> 'goOn', r ->> 'schedules', r ->> 'unanswered', r -> 'unread',
                r ->> 'mode', r ->> 'model', r ->> 'effort', r ->> 'launch', r ->> 'tools',
                r ->> 'unsaid', r ->> 'extra'
             FROM (SELECT ?2 AS r)",
            params![id, row.to_string()],
        )
        .unwrap();
}

fn one_to_return(changes: Value) -> Fixture {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "One", START);
    add_return(&fx, "01A", changes);
    remember(&fx, of_new_ones(different_work()), &[]);
    fx
}

async fn started(fx: &Fixture) -> Sessions {
    let sessions = fx.open().with_version(NOW.to_string());
    sessions.expect_returns(&fx.data).await;
    sessions
}

async fn brought_back(fx: &Fixture) -> Sessions {
    let sessions = started(fx).await;
    sessions.bring_back();
    wait("the rows to go", || rows(fx).is_empty()).await;
    sessions
}

fn is_back(sessions: &Sessions, id: &str) -> bool {
    let now = sessions.state_of(id);
    now.state != SessionState::Ended && !now.returning
}

fn calls(fx: &Fixture) -> Vec<Value> {
    fx.driver.calls().iter().map(|call| json!(call)).collect()
}

fn resumed(fx: &Fixture) -> Vec<String> {
    let calls = calls(fx).into_iter();
    calls
        .filter_map(|call| call["resume"].as_str().map(str::to_string))
        .collect()
}

fn calls_after_the_return(fx: &Fixture, session: &str) -> Vec<Value> {
    let calls = calls(fx);
    let start = calls.iter().rposition(|call| call["resume"] == session);
    let after = calls[start.unwrap()..].iter();
    after
        .filter(|call| call["agentSessionId"] == session)
        .cloned()
        .collect()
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
        }) => json!(news)["event"].as_str()?.to_string(),
        Some(mail) => format!("mail: {}", mail.text),
        None => text.to_string(),
    })
}

fn told(fx: &Fixture, session: &str) -> Vec<String> {
    let after = calls_after_the_return(fx, session);
    after.iter().filter_map(said_in).collect()
}

fn letter(text: &str) -> Mail {
    let from = MailFrom {
        session: "01MB".to_string(),
        title: "Release".to_string(),
        agent: "Codex".to_string(),
        machine: "OFFICE-PC".to_string(),
    };
    Mail::new(from, text)
}

fn notes(sessions: &Sessions, id: &str) -> Value {
    json!(sessions.state_of(id).return_notes)
}

async fn asking(fx: &Fixture, sessions: &Sessions, text: &str) -> String {
    let id = fx.create(sessions, text).await;
    let waits = || sessions.state_of(&id).state == SessionState::Waiting;
    wait("its question", waits).await;
    id
}

async fn idle(fx: &Fixture, sessions: &Sessions, text: &str) -> String {
    let id = fx.create(sessions, text).await;
    let over = || !sessions.state_of(&id).turn_running;
    wait("the end of its turn", over).await;
    sync(sessions, &id).await;
    id
}

async fn allow(sessions: &Sessions, id: &str) {
    let request = sessions.items(id).await.unwrap().pending[0]
        .request_id
        .clone();
    let option_id = "allow".to_string();
    let allow = Answer::Option { option_id };
    sessions.answer(id, &request, allow).await.unwrap();
}

async fn stops(sessions: &Sessions, id: &str) {
    loop {
        let items = sessions.items(id).await.unwrap();
        if items.queued.is_empty() && !items.turn_running {
            return;
        }
        tokio::task::yield_now().await;
    }
}

fn agent_session(fx: &Fixture, id: &str) -> String {
    let rows = fx.rows();
    rows.iter().find(|row| row.0 == id).unwrap().2.clone()
}

fn shut_down(sessions: &Sessions) -> JoinHandle<()> {
    let sessions = sessions.clone();
    tokio::spawn(async move { sessions.shutdown(UPDATE).await })
}

async fn is_stopping(sessions: &Sessions) {
    let mut stopping = sessions.stopping();
    stopping.wait_for(|stopping| *stopping).await.unwrap();
}

struct HeldDatabase {
    release: std::sync::mpsc::Sender<()>,
    held: JoinHandle<Result<(), String>>,
}

impl HeldDatabase {
    async fn of(sessions: &Sessions) -> HeldDatabase {
        let (release, released) = std::sync::mpsc::channel();
        let (holds, is_held) = tokio::sync::oneshot::channel();
        let db = sessions.db.clone();
        let held = tokio::spawn(async move {
            db.call(move |_| {
                let _ = holds.send(());
                let _ = released.recv();
                Ok(())
            })
            .await
        });
        is_held.await.unwrap();
        HeldDatabase { release, held }
    }

    async fn release(self) {
        self.release.send(()).unwrap();
        self.held.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn what_a_stop_writes_down() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open().with_version(BEFORE.to_string());
    let asked = asking(&fx, &sessions, "#question 1").await;
    let stopped_by_user = asking(&fx, &sessions, "#question 2").await;
    let written_to = asking(&fx, &sessions, "#question 3").await;
    sessions.ask_to_stop().await;
    allow(&sessions, &asked).await;
    sessions.interrupt(&stopped_by_user).await.unwrap();
    sessions.interrupt(&written_to).await.unwrap();
    for id in [&asked, &stopped_by_user, &written_to] {
        stops(&sessions, id).await;
    }
    sessions
        .prompt(&written_to, "one more thing", &[])
        .await
        .unwrap();
    stops(&sessions, &written_to).await;

    let resumed = idle(&fx, &sessions, "hi").await;
    sessions.end(&resumed).await.unwrap();
    let has_ended = || sessions.state_of(&resumed).state == SessionState::Ended;
    wait("its end", has_ended).await;
    let turn = fx.create(&sessions, "#turn").await;
    let question = asking(&fx, &sessions, "#question 4").await;
    let schedule = idle(&fx, &sessions, "#schedule").await;
    let from = Caller::Elsewhere {
        launch: None,
        tools: Some("a list".to_string()),
    };
    let (elsewhere, launch) = sessions
        .create_as(&fx.ok.id, &fx.work_str(), "hi", from)
        .await
        .unwrap();
    stops(&sessions, &elsewhere.id).await;

    let ending = idle(&fx, &sessions, "hi").await;
    fx.write_script(with(
        of_new_ones(different_work()),
        "close",
        json!({"exit": false}),
    ));
    sessions.end(&ending).await.unwrap();
    let is_closed = |call: &ScriptCall| matches!(call, ScriptCall::Close { .. });
    wait("it to be asked to end", || {
        fx.driver
            .calls()
            .iter()
            .filter(|call| is_closed(call))
            .count()
            == 2
    })
    .await;
    fx.write_script(live(json!({"hang": true}), json!({})));
    let starts = || {
        let calls = fx.driver.calls();
        let starts = calls
            .iter()
            .filter(|c| matches!(c, ScriptCall::Start { .. }));
        starts.count()
    };
    let before = starts();
    let (all, agent, work, id) = (
        sessions.clone(),
        fx.ok.id.clone(),
        fx.work_str(),
        resumed.clone(),
    );
    tokio::spawn(
        async move { tokio::join!(all.create(&agent, &work, "hi"), all.resume(&id, None)) },
    );
    wait("both starts", || starts() == before + 2).await;

    sessions.begin_shutdown(UPDATE, Instant::now() + STOP_LIMIT);
    sessions.write_returns().await;

    let launch = launch.unwrap();
    let nothing_set = json!({"mode": null, "model": null, "effort": null});
    let owned = json!({"launch": launch.as_str(), "tools": "a list"});
    let want = [
        (asked, json!({"goOn": 1})),
        (stopped_by_user, json!({})),
        (written_to, json!({"goOn": 1})),
        (resumed, nothing_set),
        (turn, json!({"goOn": 1})),
        (question, json!({"goOn": 1, "unanswered": 1})),
        (schedule, json!({"schedules": 1})),
        (elsewhere.id, owned),
    ];
    let want: BTreeMap<String, Value> = want
        .into_iter()
        .map(|(id, changes)| (id, row(changes)))
        .collect();
    assert_eq!(rows(&fx), want);
}

#[tokio::test]
async fn a_kept_session_never_looks_ended() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = asking(&fx, &sessions, "#question").await;
    let compact = HubCommand::Compact {
        instruction: Some("keep it short".to_string()),
    };
    sessions.prompt(&id, "read this", &[]).await.unwrap();
    sessions.command(&id, compact).await.unwrap();
    sessions.deliver(&id, letter("a mail")).await.unwrap();
    sessions.ask_to_stop().await;
    let mut sub = subscribe(&sessions).await;
    while sessions.items(&id).await.unwrap().queued.len() < 4 {
        tokio::task::yield_now().await;
    }

    sessions.shutdown(UPDATE).await;

    let mut closed = Vec::new();
    for event in ready_now(&mut sub).await {
        assert_ne!(event["data"]["state"], "ended", "{event}");
        let owner = event["data"].get("owner");
        assert!(owner.is_none_or(|owner| !owner.is_null()), "{event}");
        match event["type"].as_str().unwrap() {
            "session.prompt_dropped" => assert_eq!(event["data"]["queueId"], "p5"),
            "session.request_closed" => closed.push(event["data"]["outcome"].clone()),
            _ => {}
        }
    }
    assert_eq!(closed, ["cancelled"]);
    let now = sessions.state_of(&id);
    assert!(now.returning && now.state == SessionState::Running);
    assert_eq!(now.owner.as_deref(), Some("self"));
    let unread = &rows(&fx)[&id]["unread"];
    assert_eq!(unread.as_array().unwrap().len(), 3);
    assert_eq!(unread[0], json!({"text": "read this"}));
    let command = json!({"name": "compact", "args": "keep it short"});
    assert_eq!(unread[1]["command"], command);
    assert_eq!(unread[2]["mail"]["text"], "a mail");
}

#[tokio::test]
async fn a_list_that_cannot_be_written() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = idle(&fx, &sessions, "hi").await;
    let locked = fx.conn();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    sessions.shutdown(UPDATE).await;
    assert!(began.elapsed() < STOP_LIMIT);
    locked.execute_batch("COMMIT").unwrap();
    sessions.db.call(|_| Ok(())).await.unwrap();
    assert_eq!(rows(&fx), BTreeMap::new());
    let log = fx.log_text();
    let why = "The open sessions will not come back after this stop";
    assert!(log.contains(why), "{log}");
    assert_eq!(started(&fx).await.state_of(&id).state, SessionState::Ended);
}

#[tokio::test]
async fn a_plain_stop_brings_none_back() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = fx.create(&sessions, "#turn").await;
    sessions.shutdown(None).await;
    assert_eq!(rows(&fx), BTreeMap::new());
    assert_eq!(started(&fx).await.state_of(&id).state, SessionState::Ended);

    let fx = one_to_return(json!({}));
    started(&fx).await.shutdown(None).await;
    let sessions = started(&fx).await;
    assert_eq!(sessions.state_of("01A").state, SessionState::Ended);
    assert_eq!(rows(&fx), BTreeMap::new());
}

fn take(conn: &mut Connection, wanted: bool) -> Vec<String> {
    let taken = table::take(conn, START, wanted).unwrap();
    taken.into_iter().map(|taken| taken.id).collect()
}

#[tokio::test]
async fn which_ones_come_back() {
    let fx = Fixture::new();
    for (id, session, changes) in [
        ("01A", S1, json!({"writtenAt": START - 600})),
        ("01B", S2, json!({"writtenAt": START - 601})),
        ("01C", S3, json!({"taken": 1})),
        ("01D", S4, json!({"stage": "held"})),
    ] {
        fx.add_row(id, &fx.ok, session, "One", START);
        add_return(&fx, id, changes);
    }
    let mut conn = fx.conn();
    assert_eq!(take(&mut conn, true), ["01A"]);
    let taken = row(json!({"writtenAt": START - 600, "taken": 1}));
    assert_eq!(rows(&fx), BTreeMap::from([("01A".to_string(), taken)]));
    assert_eq!(take(&mut conn, true), Vec::<String>::new());
    assert_eq!(rows(&fx), BTreeMap::new());

    add_return(&fx, "01A", json!({}));
    let no_return = fx.data.join(NO_RETURN_FILE);
    std::fs::write(&no_return, "").unwrap();
    let sessions = started(&fx).await;
    assert_eq!(sessions.state_of("01A").state, SessionState::Ended);
    assert_eq!(rows(&fx), BTreeMap::new());
    assert!(!no_return.exists());
}

#[tokio::test]
async fn an_old_no_return_does_not_count() {
    for (written_after_the_stop, comes_back) in [(false, true), (true, false)] {
        let fx = Fixture::new();
        fx.write_script(of_new_ones(different_work()));
        let sessions = fx.open();
        let id = fx.create(&sessions, "#turn").await;
        let no_return = fx.data.join(NO_RETURN_FILE);
        std::fs::write(&no_return, "").unwrap();
        sessions.shutdown(UPDATE).await;
        assert!(!no_return.exists());
        if written_after_the_stop {
            std::fs::write(&no_return, "").unwrap();
        }
        let sessions = started(&fx).await;
        assert_eq!(sessions.state_of(&id).returning, comes_back);
        assert!(!no_return.exists());
    }
}

#[tokio::test]
async fn the_first_list_has_them_with_their_owner() {
    let fx = one_to_return(json!({}));
    fx.add_row("01B", &fx.ok, S2, "Two", START);
    add_return(&fx, "01B", json!({"launch": "a launch", "tools": "a list"}));
    let sessions = started(&fx).await;
    let (first, _) = sessions.list().await.unwrap();
    let owner = Launch::from_header("a launch").label();
    let seen = |view: &SessionView| (view.returning, view.state, view.owner.clone().unwrap());
    let seen: Vec<_> = first.iter().map(seen).collect();
    let running = SessionState::Running;
    let own = "self".to_string();
    assert_eq!(seen, [(true, running, owner), (true, running, own)]);
}

#[tokio::test(start_paused = true)]
async fn it_waits_for_the_install() {
    let is_installing = Arc::new(AtomicBool::new(true));
    let asked = Arc::new(AtomicUsize::new(0));
    let installing = || {
        let (is_installing, asked) = (is_installing.clone(), asked.clone());
        Arc::new(move || {
            asked.fetch_add(1, Ordering::SeqCst);
            is_installing.load(Ordering::SeqCst)
        })
    };
    let fx = one_to_return(json!({}));
    let sessions = fx.open().with_installing(installing());
    sessions.expect_returns(&fx.data).await;
    sessions.bring_back();
    wait("it to ask twice", || asked.load(Ordering::SeqCst) >= 2).await;
    assert_eq!(resumed(&fx), Vec::<String>::new());
    assert!(sessions.state_of("01A").returning);
    is_installing.store(false, Ordering::SeqCst);
    wait("its return", || is_back(&sessions, "01A")).await;

    is_installing.store(true, Ordering::SeqCst);
    asked.store(0, Ordering::SeqCst);
    let fx = one_to_return(json!({"event": "restart"}));
    let sessions = fx.open().with_installing(installing());
    sessions.expect_returns(&fx.data).await;
    sessions.bring_back();
    wait("its return", || is_back(&sessions, "01A")).await;
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn four_at_a_time() {
    let of_six = [
        ("01F", S6),
        ("01E", S5),
        ("01D", S4),
        ("01C", S3),
        ("01B", S2),
        ("01A", S1),
    ];
    for hanging in [6, 3] {
        let fx = Fixture::new();
        for (id, session) in of_six {
            fx.add_row(id, &fx.ok, session, "One", START);
            add_return(&fx, id, json!({}));
        }
        let hang = |(_, session): &(&'static str, &'static str)| (*session, json!({"hang": true}));
        let special: Vec<_> = of_six[..hanging].iter().map(hang).collect();
        remember(&fx, of_new_ones(different_work()), &special);
        let sessions = started(&fx).await;
        sessions.bring_back();
        if hanging == 6 {
            wait("four starts", || resumed(&fx).len() == 4).await;
            fx.create(&sessions, "a new one").await;
            assert_eq!(resumed(&fx).len(), 4);
        }
        for (id, _) in &of_six[hanging..] {
            wait("its return", || is_back(&sessions, id)).await;
        }
        for (id, _) in &of_six[..hanging] {
            assert!(sessions.state_of(id).returning, "{id}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn one_that_fails_holds_up_no_other() {
    let fx = Fixture::new();
    let gone = fx.work.join("gone").to_string_lossy().into_owned();
    for (id, agent, session) in [
        ("01A", &fx.ok, S1),
        ("01B", &fx.ok, S2),
        ("01C", &fx.off, S3),
        ("01D", &fx.ok, S4),
        ("01E", &fx.ok, S5),
    ] {
        fx.add_row(id, agent, session, "One", START);
        add_return(&fx, id, json!({}));
    }
    let moved = "UPDATE sessions SET cwd = ?1 WHERE id = '01D'";
    fx.conn().execute(moved, [&gone]).unwrap();
    let boom = json!({"error": {"kind": "spawn", "message": "boom"}});
    let special = [(S2, boom), (S5, json!({"hang": true}))];
    remember(&fx, of_new_ones(different_work()), &special);
    let (notices, mut given) = unbounded_channel();
    let sessions = fx.open().with_notices(notices);
    sessions.expect_returns(&fx.data).await;
    let mut sub = subscribe(&sessions).await;
    let began = Instant::now();
    sessions.bring_back();
    wait("the good one", || is_back(&sessions, "01A")).await;
    assert!(began.elapsed() < Duration::from_secs(30));
    until(&mut sub, "session.updated", |event| {
        event["session"] == "01E" && event["data"]["state"] == "ended"
    })
    .await;
    assert!(began.elapsed() >= Duration::from_secs(30));

    let (all, _) = sessions.list().await.unwrap();
    for (id, reason) in [
        ("01B", "Couldn't start the CLI: boom".to_string()),
        ("01C", fx.hint(&fx.off)),
        ("01D", format!("{gone} doesn't exist or isn't a folder.")),
        ("01E", "No reply within 30 seconds.".to_string()),
    ] {
        let view = all.iter().find(|view| view.id == id).unwrap();
        assert_eq!(view.state, SessionState::Ended, "{id}");
        assert_eq!(view.exit_reason, Some(reason));
        assert!(!view.returning && view.attention.is_none(), "{id}");
    }
    assert!(given.try_recv().is_err());
    wait("the rows to go", || rows(&fx).is_empty()).await;
    remember(&fx, of_new_ones(different_work()), &[]);
    let view = sessions.resume("01B", None).await.unwrap();
    assert_eq!(view.state, SessionState::Running);
}

async fn texts(sessions: &Sessions, id: &str) -> Vec<(String, bool)> {
    let items = json!(sessions.items(id).await.unwrap().items);
    let items = items.as_array().unwrap().iter();
    let of_user = items.filter(|item| item["type"] == "user");
    of_user
        .map(|item| {
            let text = item["text"].as_str().unwrap().to_string();
            (text, item["sent"] != false)
        })
        .collect()
}

fn said(texts: &[(&str, bool)]) -> Vec<(String, bool)> {
    let said = texts.iter();
    said.map(|(text, sent)| ((*text).to_string(), *sent))
        .collect()
}

#[tokio::test]
async fn talking_to_one_on_its_way() {
    let fx = one_to_return(json!({}));
    for (id, session) in [("01B", S2), ("01C", S3), ("01D", S4)] {
        fx.add_row(id, &fx.ok, session, "One", START);
        add_return(&fx, id, json!({}));
    }
    remember(&fx, of_new_ones(different_work()), &[]);
    let sessions = started(&fx).await;

    let stranger = Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let refused = sessions.may_talk("01A", &stranger).await;
    assert_eq!(refused, Err(SessionError::StartedElsewhere));
    sessions.may_talk("01A", &Caller::Here).await.unwrap();
    let queue_id = sessions.prompt("01A", "are you there?", &[]).await.unwrap();
    let opened = sessions.items("01A").await.unwrap();
    assert_eq!(opened.queued[0].queue_id, queue_id);
    assert_eq!(opened.queued[0].text, "are you there?");
    assert!(opened.session.returning);
    assert_eq!(texts(&sessions, "01A").await, said(&[("earlier", true)]));

    sessions.end("01C").await.unwrap();
    let now = sessions.state_of("01C");
    assert_eq!((now.state, now.returning), (SessionState::Ended, false));
    assert_eq!(now.owner, None);
    sessions.delete("01D").await.unwrap();
    assert_eq!(rows(&fx).into_keys().collect::<Vec<_>>(), ["01A", "01B"]);

    let all = sessions.clone();
    let resuming = tokio::spawn(async move { all.resume("01B", None).await });
    sessions.bring_back();
    assert_eq!(resuming.await.unwrap().unwrap().agent_session_id, S2);
    wait("the rows to go", || rows(&fx).is_empty()).await;
    let mut starts = resumed(&fx);
    starts.sort();
    assert_eq!(starts, [S1, S2]);
    assert_eq!(told(&fx, S1), ["are you there?"]);
    let later = sessions.prompt("01A", "and now?", &[]).await.unwrap();
    assert_ne!(later, queue_id);

    let fx = one_to_return(json!({}));
    let sessions = started(&fx).await;
    sessions.remove_agent(&fx.ok.id).await.unwrap();
    assert_eq!(sessions.list().await.unwrap().0, []);
    assert_eq!(rows(&fx), BTreeMap::new());
}

#[tokio::test]
async fn a_message_to_one_that_does_not_come_back() {
    let fx = one_to_return(json!({}));
    let boom = json!({"error": {"kind": "spawn", "message": "boom"}});
    remember(&fx, of_new_ones(different_work()), &[(S1, boom)]);
    let sessions = started(&fx).await;
    let queue_id = sessions.prompt("01A", "are you there?", &[]).await.unwrap();
    let mut sub = subscribe(&sessions).await;
    sessions.bring_back();
    let seen = until(&mut sub, "session.updated", |event| {
        event["data"]["state"] == "ended"
    })
    .await;
    let dropped = seen.iter().find(|e| e["type"] == "session.prompt_dropped");
    assert_eq!(dropped.unwrap()["data"]["queueId"], queue_id.as_str());
    remember(&fx, of_new_ones(different_work()), &[]);
    let not_sent = said(&[("earlier", true), ("are you there?", false)]);
    assert_eq!(texts(&sessions, "01A").await, not_sent);
}

#[tokio::test]
async fn stopped_again_on_the_way() {
    let unread = json!([{"text": "unread"}]);
    let fx = one_to_return(json!({"goOn": 1, "unanswered": 1, "unread": unread}));
    remember(
        &fx,
        of_new_ones(different_work()),
        &[(S1, json!({"hang": true}))],
    );
    let sessions = started(&fx).await;
    sessions
        .prompt("01A", "sent on the way", &[])
        .await
        .unwrap();
    fx.clock.advance(60);
    sessions.shutdown(RESTART).await;
    let unread = json!([{"text": "unread"}, {"text": "sent on the way"}]);
    let kept = row(json!({
        "event": "restart", "writtenAt": START + 60, "goOn": 1, "unanswered": 1,
        "unread": unread,
    }));
    let kept = BTreeMap::from([("01A".to_string(), kept)]);
    assert_eq!(rows(&fx), kept);
    let now = sessions.state_of("01A");
    assert!(now.returning && now.owner.as_deref() == Some("self"));

    let sessions = started(&fx).await;
    sessions.bring_back();
    wait("its start", || resumed(&fx).len() == 1).await;
    sessions.shutdown(RESTART).await;
    assert_eq!(rows(&fx), kept);

    remember(&fx, of_new_ones(different_work()), &[]);
    brought_back(&fx).await;
    let given = ["unread", "sent on the way", "restarted"];
    assert_eq!(told(&fx, S1), given);
}

fn settings_of_before(changes: Value) -> Value {
    let mut row = json!({"mode": "auto", "model": "fast", "effort": "high", "goOn": 1,
                         "unread": [{"text": "read this"}]});
    for (key, value) in changes.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

fn refusal() -> Value {
    json!({"reply": "reject", "message": "not now"})
}

#[tokio::test]
async fn the_settings_come_first() {
    let fx = one_to_return(settings_of_before(json!({})));
    let sessions = started(&fx).await;
    sessions
        .prompt("01A", "sent on the way", &[])
        .await
        .unwrap();
    sessions.bring_back();
    wait("the rows to go", || rows(&fx).is_empty()).await;
    let calls = calls_after_the_return(&fx, S1);
    let what: Vec<&str> = calls.iter().map(|c| c["call"].as_str().unwrap()).collect();
    assert_eq!(what[..4], ["set_mode", "set_model", "set_effort", "prompt"]);
    assert_eq!(told(&fx, S1), ["read this", "updated", "sent on the way"]);
    assert_eq!(notes(&sessions, "01A"), json!([]));
    let opened = sessions.items("01A").await.unwrap();
    assert_eq!(opened.mode.as_deref(), Some("auto"));
    assert_eq!(opened.model.as_deref(), Some("fast"));
    assert_eq!(opened.effort.as_deref(), Some("high"));
}

#[tokio::test]
async fn without_its_mode_it_is_not_told_to_go_on() {
    let script = || of_new_ones(different_work());
    let only_ask = json!({"modes": [{"id": "default", "name": "Ask"}]});
    for (script, name, why) in [
        (with(script(), "start", only_ask), "auto", "Not offered now"),
        (with(script(), "setMode", refusal()), "Auto", "not now"),
    ] {
        let fx = one_to_return(settings_of_before(json!({"schedules": 1})));
        remember(&fx, script, &[]);
        let sessions = brought_back(&fx).await;
        let want = json!([{"kind": "mode", "name": name, "why": why}]);
        assert_eq!(notes(&sessions, "01A"), want);
        assert_eq!(told(&fx, S1), ["read this"]);
    }
}

#[tokio::test]
async fn without_its_model_it_goes_on() {
    let fx = one_to_return(settings_of_before(json!({})));
    let one_model = json!({"models": [{"id": "default", "name": "Default"}]});
    let script = with(of_new_ones(different_work()), "start", one_model);
    remember(&fx, with(script, "setEffort", refusal()), &[]);
    let sessions = brought_back(&fx).await;
    let want = json!([
        {"kind": "model", "name": "fast", "why": "Not offered now"},
        {"kind": "effort", "name": "High", "why": "not now"},
    ]);
    assert_eq!(told(&fx, S1), ["read this", "updated"]);
    assert_eq!(notes(&sessions, "01A"), want);
    sessions.deliver("01A", letter("a mail")).await.unwrap();
    assert_eq!(notes(&sessions, "01A"), want);

    let mut sub = subscribe(&sessions).await;
    sessions.prompt("01A", "go on then", &[]).await.unwrap();
    assert_eq!(notes(&sessions, "01A"), json!([]));
    until(&mut sub, "session.updated", |event| {
        event["data"]["returnNotes"] == json!([])
    })
    .await;

    let fx = one_to_return(settings_of_before(json!({})));
    let script = with(of_new_ones(different_work()), "setMode", refusal());
    remember(&fx, script, &[]);
    let sessions = brought_back(&fx).await;
    assert_eq!(notes(&sessions, "01A")[0]["kind"], "mode");
    sessions.end("01A").await.unwrap();
    let has_ended = || sessions.state_of("01A").state == SessionState::Ended;
    wait("its end", has_ended).await;
    assert_eq!(notes(&sessions, "01A"), json!([]));
}

#[tokio::test]
async fn unread_ones_come_after_a_restart() {
    let picture = |digit: &str| format!("{}.png", digit.repeat(64));
    let (kept, gone) = (picture("a"), picture("b"));
    let compact = json!({"name": "compact", "args": "keep it short"});
    let fx = one_to_return(json!({"goOn": 1, "unread": [
        {"text": "look", "pictures": [kept]},
        {"text": "/compact keep it short", "command": compact},
        {"text": "a mail", "mail": letter("a mail")},
        {"text": "and this", "pictures": [gone]},
    ]}));
    let attachments = fx.data.join("attachments");
    std::fs::create_dir_all(&attachments).unwrap();
    std::fs::write(attachments.join(&kept), "a picture").unwrap();
    let sessions = started(&fx).await;
    let waiting = sessions.items("01A").await.unwrap().queued;
    let waiting: Vec<&str> = waiting.iter().map(|queued| queued.text.as_str()).collect();
    assert_eq!(
        waiting,
        ["look", "/compact keep it short", "a mail", "and this"]
    );
    sessions
        .prompt("01A", "sent on the way", &[])
        .await
        .unwrap();
    let mut sub = subscribe(&sessions).await;
    sessions.bring_back();
    let seen = until(&mut sub, "session.user_message", |event| {
        event["data"]["text"] == "/compact keep it short"
    })
    .await;

    let told = told(&fx, S1);
    assert!(told[0].starts_with("look"), "{told:?}");
    let then = ["mail: a mail", "updated", "sent on the way", "/compact"];
    assert_eq!(told[1..], then);
    let calls = calls_after_the_return(&fx, S1);
    assert_eq!(calls[0]["pictures"][0]["mediaType"], "image/png");
    let dropped = seen.iter().find(|e| e["type"] == "session.prompt_dropped");
    let gone = json!({"queueId": "p4", "reason": "A picture is no longer there. Add it again."});
    assert_eq!(dropped.unwrap()["data"], gone);
    let shown = texts(&sessions, "01A").await;
    assert!(shown.contains(&("and this".to_string(), false)));
}

#[test]
fn who_is_told_what() {
    let returning = |event, from: &str, [go_on, schedules, unanswered]: [bool; 3]| Returning {
        agent_id: String::new(),
        owner: hub_live::caller::Owner::Here,
        event,
        from_version: from.to_string(),
        unfinished: Unfinished {
            go_on,
            schedules,
            unanswered,
        },
        settings: Settings::default(),
        unsaid: false,
        extra: None,
        unread: Vec::new(),
        sent_since: Vec::new(),
        over: tokio::sync::watch::Sender::default(),
    };
    let news = |event, from, unfinished| json!(returning(event, from, unfinished).news(NOW));
    let (update, restart) = (StopReason::Update, StopReason::Restart);
    let go_on = [true, false, false];

    let restarted = json!({"event": "restarted", "schedules": false, "unanswered": false});
    assert_eq!(news(restart, BEFORE, go_on), restarted);
    let updated =
        json!({"event": "updated", "version": NOW, "schedules": false, "unanswered": false});
    assert_eq!(news(update, BEFORE, go_on), updated);
    let not_updated = json!({"event": "not_updated", "schedules": false, "unanswered": false});
    assert_eq!(news(update, NOW, go_on), not_updated);

    let everything = json!({"event": "restarted", "schedules": true, "unanswered": true});
    assert_eq!(news(restart, NOW, [true, true, true]), everything);
    let only_schedules =
        json!({"event": "restarted", "schedules": true, "unanswered": false, "idle": true});
    assert_eq!(news(restart, NOW, [false, true, false]), only_schedules);
    assert_eq!(news(restart, NOW, [false, false, false]), Value::Null);
}

#[tokio::test]
async fn an_idle_one_only_opens() {
    let fx = one_to_return(json!({}));
    let sessions = brought_back(&fx).await;
    assert!(is_back(&sessions, "01A"));
    assert_eq!(told(&fx, S1), Vec::<String>::new());
}

#[tokio::test]
async fn one_read_while_stopping_is_not_given_again() {
    let fx = Fixture::new();
    let mut script = of_new_ones(json!({
        "prompts": [{"steps": []}],
        "addPrompts": [{"match": "commit it", "read": "turn", "steps": [turn_done()]},
                       {"read": "never"}],
    }));
    script["live"]["close"] = json!({"exit": false, "steps": [turn_done()]});
    fx.write_script(script);
    let sessions = fx.open();
    let id = fx.create(&sessions, "work").await;
    sessions.prompt(&id, "commit it", &[]).await.unwrap();
    sessions.prompt(&id, "never read", &[]).await.unwrap();
    let mut sub = subscribe(&sessions).await;
    let stopped = shut_down(&sessions);
    until(&mut sub, "session.user_message", |event| {
        event["data"]["text"] == "commit it"
    })
    .await;
    let unread = json!([{"text": "never read"}]);
    wait("the list to change", || rows(&fx)[&id]["unread"] == unread).await;
    stopped.abort();
}

#[tokio::test]
async fn one_read_right_before_the_stop_is_not_given_again() {
    let fx = Fixture::new();
    let mut work = different_work();
    work["answers"] = json!([]);
    work["addPrompts"] = json!([{}]);
    fx.write_script(of_new_ones(work));
    let sessions = fx.open();
    let id = asking(&fx, &sessions, "#question").await;
    sessions.prompt(&id, "commit it", &[]).await.unwrap();
    let mut sub = subscribe(&sessions).await;
    let marks = sessions.marks.lock().await;
    allow(&sessions, &id).await;
    until(&mut sub, "session.user_message", |event| {
        event["data"]["text"] == "commit it"
    })
    .await;
    let stopped = shut_down(&sessions);
    is_stopping(&sessions).await;
    drop(marks);
    stopped.await.unwrap();
    let kept = &rows(&fx)[&id];
    assert_eq!(kept["unread"], json!([]));
    assert_eq!(kept["goOn"], 1);
}

#[tokio::test]
async fn one_on_its_way_to_the_agent_comes_after_the_restart() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = idle(&fx, &sessions, "hi").await;
    let mut sub = subscribe(&sessions).await;
    let locked = fx.conn();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (all, to) = (sessions.clone(), id.clone());
    let sent = tokio::spawn(async move { all.prompt(&to, "do it", &[]).await });
    until(&mut sub, "session.prompt_queued", |event| {
        event["data"]["text"] == "do it"
    })
    .await;
    let stopped = shut_down(&sessions);
    is_stopping(&sessions).await;
    locked.execute_batch("COMMIT").unwrap();
    stopped.await.unwrap();
    sent.await.unwrap().unwrap();
    let kept = &rows(&fx)[&id];
    assert_eq!(kept["unread"], json!([{"text": "do it"}]));
    assert_eq!(kept["goOn"], 1);
    assert!(calls(&fx).iter().all(|call| call["text"] != "do it"));
}

#[tokio::test]
async fn one_that_comes_after_the_list_was_made_is_refused() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = idle(&fx, &sessions, "hi").await;
    sessions.begin_shutdown(UPDATE, Instant::now() + STOP_LIMIT);
    let refused = sessions.prompt(&id, "too late", &[]).await;
    assert_eq!(refused, Err(SessionError::ShuttingDown));
    sessions.write_returns().await;
    assert_eq!(rows(&fx)[&id]["unread"], json!([]));
    assert!(calls(&fx).iter().all(|call| call["text"] != "too late"));
}

#[tokio::test]
async fn a_command_cancelled_while_stopping_does_not_run_later() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = asking(&fx, &sessions, "#question").await;
    let compact = HubCommand::Compact { instruction: None };
    let queue_id = sessions.command(&id, compact).await.unwrap();
    let database = HeldDatabase::of(&sessions).await;
    let stopped = shut_down(&sessions);
    is_stopping(&sessions).await;
    sessions.cancel_queued(&id, &queue_id).await.unwrap();
    database.release().await;
    stopped.await.unwrap();
    assert_eq!(rows(&fx)[&id]["unread"], json!([]));
}

async fn stop_after_the_first_message(fx: &Fixture, set_mode: Value) -> Value {
    let mut slowly = set_mode;
    slowly["delayMs"] = json!(1000);
    let script = with(of_new_ones(different_work()), "setMode", slowly);
    remember(fx, script, &[]);
    let sessions = started(fx).await;
    let mut sub = subscribe(&sessions).await;
    sessions.bring_back();
    let sets_mode = |call: &Value| call["call"] == "set_mode";
    wait_while_time_stands("its mode to be set", || calls(fx).iter().any(sets_mode)).await;
    let marks = sessions.marks.lock().await;
    until(&mut sub, "session.user_message", |_| true).await;
    let stopped = shut_down(&sessions);
    is_stopping(&sessions).await;
    drop(marks);
    stopped.await.unwrap();
    rows(fx).remove("01A").unwrap()
}

#[tokio::test(start_paused = true)]
async fn stopped_again_while_they_are_given_back() {
    let unread = json!([{"text": "first"}, {"text": "second"}]);
    let before = json!({"mode": "auto", "goOn": 1, "unanswered": 1, "unread": unread});
    let fx = one_to_return(before);
    let kept = stop_after_the_first_message(&fx, json!({})).await;
    assert_eq!(told(&fx, S1), ["first"]);
    assert_eq!(kept["unread"], json!([{"text": "second"}]));
    assert_eq!([&kept["goOn"], &kept["unanswered"]], [1, 1]);
}

#[tokio::test(start_paused = true)]
async fn stopped_again_without_its_mode_it_still_wants_it() {
    let fx = one_to_return(settings_of_before(json!({})));
    let kept = stop_after_the_first_message(&fx, refusal()).await;
    assert_eq!(kept["mode"], "auto");
    assert_eq!(kept["goOn"], 1);
    let sessions = brought_back(&fx).await;
    assert_eq!(told(&fx, S1), Vec::<String>::new());
    assert_eq!(notes(&sessions, "01A")[0]["kind"], "mode");
}

#[tokio::test]
async fn a_letter_of_the_team_waits_where_the_team_keeps_it() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = asking(&fx, &sessions, "#question").await;
    sessions.prompt(&id, "typed", &[]).await.unwrap();
    let of_the_team = TeamMail {
        id: "m1".to_string(),
        mail: letter("from the team"),
        wake: true,
        start: false,
    };
    let (status, _) = sessions.team_mail(&id, of_the_team, Caller::Here).await;
    assert_eq!(status.unwrap().state, MailState::Waiting);
    sessions.shutdown(UPDATE).await;
    assert_eq!(rows(&fx)[&id]["unread"], json!([{"text": "typed"}]));

    remember(&fx, of_new_ones(different_work()), &[]);
    brought_back(&fx).await;
    let told = told(&fx, &agent_session(&fx, &id));
    let with_letter = told.iter().filter(|text| text.contains("from the team"));
    assert_eq!(with_letter.count(), 1, "{told:?}");
    assert!(told[0].ends_with("typed"), "{told:?}");
    let left = "SELECT COUNT(*) FROM team_mail";
    let left: i64 = fx.conn().query_row(left, [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_locked_database_holds_up_neither_the_stop_nor_the_sessions() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [{"steps": []}], "addPrompts": [{"read": "never"}]}),
    ));
    let sessions = fx.open();
    let id = fx.create(&sessions, "work").await;
    let mut unread = Vec::new();
    for text in ["1", "2", "3", "4"] {
        unread.push(sessions.prompt(&id, text, &[]).await.unwrap());
    }
    let left_after = |millis| Instant::now() + Duration::from_millis(millis);

    sessions.begin_shutdown(UPDATE, left_after(10_000));
    sessions.write_returns().await;
    assert_eq!(rows(&fx)[&id]["unread"].as_array().unwrap().len(), 4);

    let locked = fx.conn();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    sessions.leave_out_of_the_list(&id, &unread[0]);
    sessions.leave_out_of_the_list(&id, &unread[1]);
    tokio::task::yield_now().await;
    assert_eq!(sessions.owner_label(&id).as_deref(), Some("self"));
    locked.execute_batch("COMMIT").unwrap();
    sessions.list_is_up_to_date().await;
    let left = json!([{"text": "3"}, {"text": "4"}]);
    assert_eq!(rows(&fx)[&id]["unread"], left);

    sessions.live().stopped_by = Some(left_after(300));
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    sessions.leave_out_of_the_list(&id, &unread[2]);
    let given_up = sessions.list_is_up_to_date();
    tokio::time::timeout(BUSY_TIMEOUT, given_up).await.unwrap();
    locked.execute_batch("COMMIT").unwrap();
    assert_eq!(rows(&fx)[&id]["unread"], left);
    let log = fx.log_text();
    assert!(log.contains("may get a message again"), "{log}");
}

fn with_a_plan_mode(rest: Value) -> Value {
    let modes =
        json!({"modes": [{"id": "default", "name": "Ask"}, {"id": "plan", "name": "Plan"}]});
    with(of_new_ones(rest), "start", modes)
}

async fn view_of(sessions: &Sessions, id: &str) -> SessionView {
    let (all, _) = sessions.list().await.unwrap();
    all.into_iter().find(|view| view.id == id).unwrap()
}

fn starts(fx: &Fixture) -> Vec<Value> {
    let calls = calls(fx).into_iter();
    let starts = calls.filter(|call| call["call"] == "start");
    starts.map(|start| start["resume"].clone()).collect()
}

async fn after_an_update(fx: &Fixture, sessions: Sessions) -> Sessions {
    sessions.shutdown(UPDATE).await;
    brought_back(fx).await
}

#[tokio::test]
async fn one_nothing_was_said_in_starts_over() {
    let fx = Fixture::new();
    fx.write_script(with_a_plan_mode(different_work()));
    let sessions = fx.open();
    let id = fx.create(&sessions, "").await;
    sync(&sessions, &id).await;
    sessions.rename(&id, "My plan").await.unwrap();
    sessions.set_pinned(&id, true).await.unwrap();
    sessions.set_mode(&id, "plan").await.unwrap();
    sync(&sessions, &id).await;
    let before = view_of(&sessions, &id).await;
    sessions.shutdown(UPDATE).await;
    assert_eq!(
        rows(&fx)[&id],
        row(json!({"unsaid": 1, "mode": "plan", "fromVersion": ""}))
    );

    let sessions = started(&fx).await;
    let opened = sessions.items(&id).await.unwrap();
    assert!(opened.session.returning);
    assert_eq!((opened.items, opened.unavailable), (Vec::new(), false));
    let mut sub = subscribe(&sessions).await;
    sessions.bring_back();
    wait("the rows to go", || rows(&fx).is_empty()).await;

    assert_eq!(starts(&fx), [Value::Null, Value::Null]);
    let (all, _) = sessions.list().await.unwrap();
    assert_eq!(all.len(), 1);
    let now = &all[0];
    assert_eq!(now.id, id);
    assert_ne!(now.agent_session_id, before.agent_session_id);
    assert_eq!(
        (&now.title, now.pinned_at),
        (&before.title, before.pinned_at)
    );
    assert_eq!(
        (now.title.as_str(), now.pinned_at),
        ("My plan", Some(START))
    );
    let events = ready_now(&mut sub).await;
    let updated = events.iter().find(|e| e["type"] == "session.updated");
    assert_eq!(
        updated.unwrap()["data"]["agentSessionId"],
        now.agent_session_id.as_str()
    );
    let opened = sessions.items(&id).await.unwrap();
    assert_eq!(opened.mode.as_deref(), Some("plan"));
    assert_eq!(calls(&fx).iter().find_map(said_in), None);
}

#[tokio::test]
async fn it_can_start_over_again() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = fx.create(&sessions, "").await;
    let first = agent_session(&fx, &id);
    let sessions = after_an_update(&fx, sessions).await;
    let second = agent_session(&fx, &id);
    let sessions = after_an_update(&fx, sessions).await;
    let third = agent_session(&fx, &id);
    assert!(first != second && second != third && first != third);
    assert_eq!(starts(&fx), [Value::Null, Value::Null, Value::Null]);

    sessions.prompt(&id, "hello", &[]).await.unwrap();
    stops(&sessions, &id).await;
    remember(&fx, of_new_ones(different_work()), &[]);
    after_an_update(&fx, sessions).await;
    assert_eq!(starts(&fx).last().unwrap(), third.as_str());
    assert_eq!(agent_session(&fx, &id), third);
}

#[tokio::test]
async fn a_message_sent_before_it_started_over_is_not_lost() {
    let fx = one_to_return(json!({"unsaid": 1}));
    let boom = json!({"error": {"kind": "history_missing"}});
    remember(&fx, of_new_ones(different_work()), &[(S1, boom)]);
    let sessions = started(&fx).await;
    sessions.prompt("01A", "hello", &[]).await.unwrap();
    sessions.shutdown(RESTART).await;
    let kept = &rows(&fx)["01A"];
    assert_eq!(
        (&kept["unsaid"], &kept["unread"]),
        (&json!(1), &json!([{"text": "hello"}]))
    );
    brought_back(&fx).await;
    let said: Vec<String> = calls(&fx).iter().filter_map(said_in).collect();
    assert_eq!(said, ["hello"]);
}

#[tokio::test]
async fn one_that_cannot_start_over() {
    let fx = one_to_return(json!({"unsaid": 1}));
    let boom = json!({"error": {"kind": "spawn", "message": "boom"}});
    remember(&fx, with(of_new_ones(json!({})), "start", boom), &[]);
    let sessions = brought_back(&fx).await;
    let view = view_of(&sessions, "01A").await;
    assert_eq!(view.state, SessionState::Ended);
    assert_eq!(
        view.exit_reason.as_deref(),
        Some("Couldn't start the CLI: boom")
    );
    assert_eq!(agent_session(&fx, "01A"), S1);
}

#[derive(Default)]
pub(in crate::sessions) struct ToolsOfAList {
    pub(in crate::sessions) asked: Mutex<Vec<Option<String>>>,
}

#[async_trait::async_trait]
impl ToolSource for ToolsOfAList {
    async fn tools(&self, _asker: &Asker, from: Option<&str>) -> Vec<ToolDef> {
        self.asked.lock().unwrap().push(from.map(str::to_string));
        let find = ToolDef {
            service: "Tracker".to_string(),
            name: "tracker_find".to_string(),
            title: None,
            description: "Finds issues.".to_string(),
            input_schema: json!({"type": "object"}),
            annotations: None,
        };
        from.map(|_| find).into_iter().collect()
    }

    async fn call(&self, _: &Asker, _: &str, _: Value, _: Option<Approved>) -> Called {
        unreachable!("nothing here calls a tool")
    }

    async fn decide(&self, _: &Asker, _: &str) -> Decision {
        unreachable!("nothing here asks")
    }

    fn changed(&self) -> watch::Receiver<u64> {
        watch::channel(0).1
    }
}

#[tokio::test]
async fn it_asks_for_the_tools_it_had() {
    let fx = one_to_return(json!({"launch": "a launch", "tools": "a list"}));
    let source = Arc::new(ToolsOfAList {
        asked: Mutex::default(),
    });
    let log = Log::new(&fx.data);
    let agent_mcp = AgentMcp::new(fx.data.clone(), 7801, NOW.to_string(), log, Vec::new());
    agent_mcp.set_source(source.clone());
    let sessions = fx.open().with_agent_mcp(Arc::new(agent_mcp));
    sessions.expect_returns(&fx.data).await;
    sessions.bring_back();
    wait("the rows to go", || rows(&fx).is_empty()).await;
    assert_eq!(*source.asked.lock().unwrap(), [Some("a list".to_string())]);
    let calls = calls(&fx);
    let start = calls.iter().find(|call| call["resume"] == S1).unwrap();
    assert_eq!(start["agentMcp"]["autoAllow"], json!(["tracker_find"]));
}
