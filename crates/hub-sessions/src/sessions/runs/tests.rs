use std::collections::BTreeSet;
use std::sync::Arc;

use hub_agent_base::session::split_mail;
use hub_base::stop::StopReason;
use hub_live::caller::Owner;
use serde_json::{Value, json};
use ulid::Ulid;

use super::{NewRun, RunSchedule, RunState, RunTo, RunView, ScheduleName, StartedRun};
use crate::sessions::live::Opening;
use crate::sessions::live::tests::{
    delay, ev, exited, live, on_prompt, ready_now, request, subscribe, sync, turn_done, until_kind,
};
use crate::sessions::tests::START;
use crate::sessions::tests::team::{Rig, nearly_full, new_script, turn_failed, wait_until};
use crate::sessions::{Caller, SessionError, Subscription};

const TEXT: &str = "Run the daily-work skill.\nAll of it.";
const FROM_ANOTHER_HUB: Caller = Caller::Elsewhere {
    launch: None,
    tools: None,
};

fn never_done() -> Value {
    new_script(json!({"prompts": [{"steps": []}], "addPrompts": [{"read": "never"}]}))
}

impl Rig {
    fn run_to(&self, to: RunTo) -> NewRun {
        NewRun {
            id: Ulid::new(),
            schedule: RunSchedule {
                id: "01JSCHEDULE".to_string(),
                name: "Daily work".to_string(),
                machine: "main-pc".to_string(),
            },
            text: TEXT.to_string(),
            to,
        }
    }

    fn run_to_new(&self) -> NewRun {
        self.run_to(RunTo::New {
            agent_id: self.fx.ok.id.clone(),
            cwd: self.fx.work_str(),
            model: None,
        })
    }

    fn run_to_session(&self, id: &str) -> NewRun {
        self.run_to(RunTo::Session(id.to_string()))
    }

    async fn start(&self, run: &NewRun) -> Result<RunView, SessionError> {
        self.sessions.start_run(run.clone(), Caller::Here).await.run
    }

    async fn state_of_run(&self, run: &NewRun) -> Result<RunView, SessionError> {
        self.sessions.run_status(&run.id.to_string()).await
    }

    fn texts_given(&self) -> Vec<String> {
        let mut calls = self.calls();
        calls.retain(|call| call["call"] == "prompt" || call["call"] == "add_prompt");
        let text = |call: &Value| {
            let given = call["text"].as_str().unwrap();
            split_mail(given).map_or_else(|| given.to_string(), |mail| mail.text)
        };
        calls.iter().map(text).collect()
    }

    fn times_given(&self) -> usize {
        self.texts_given().iter().filter(|t| *t == TEXT).count()
    }

    fn mails_kept(&self) -> i64 {
        let count = "SELECT count(*) FROM team_mail";
        self.fx.conn().query_row(count, [], |r| r.get(0)).unwrap()
    }

    async fn assert_refused(&self, run: &NewRun, code: &str) {
        let (sessions, given) = (self.list().await, self.times_given());
        let refused = self.start(run).await.unwrap_err();
        assert_eq!(refused.code(), code);
        let unknown = Err(SessionError::RunNotFound);
        assert_eq!(self.state_of_run(run).await, unknown, "{code}");
        let ids = |list: &[Value]| -> BTreeSet<String> {
            list.iter().map(|one| one["id"].to_string()).collect()
        };
        assert_eq!(ids(&self.list().await), ids(&sessions), "{code}");
        assert_eq!(self.mails_kept(), 0, "{code}");
        if code != "AGENT_REJECTED" {
            assert_eq!(self.times_given(), given, "{code}");
        }
    }

    async fn assert_opens_one(&self, run: &NewRun) {
        let (sessions, given) = (self.list().await.len(), self.times_given());
        for _ in 0..2 {
            self.start(run).await.unwrap();
        }
        assert_eq!(self.list().await.len(), sessions + 1);
        assert_eq!(self.times_given(), given + 1);
    }

    async fn fill_the_quota(&self) {
        self.write_script(new_script(on_prompt(json!([nearly_full()]))));
        let filling = self.create("fill").await;
        self.wait_ended(&filling).await;
        self.write_script(never_done());
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_knows_its_schedule() {
    let mut rig = Rig::new();
    let by_user = rig.create("hi").await;
    let schedule = ScheduleName {
        id: "01JSCHEDULE".to_string(),
        name: "Daily work".to_string(),
    };
    let opening = Opening {
        id: "01JOPENED".to_string(),
        agent_id: &rig.fx.ok.id,
        cwd: &rig.fx.work_str(),
        title: schedule.name.clone(),
        title_by_user: true,
        lead: None,
        schedule: Some(schedule),
        has_prompt: false,
    };
    let (view, _) = rig.sessions.open_new(opening, Owner::Here).await.unwrap();
    let named = json!({"id": "01JSCHEDULE", "name": "Daily work"});
    assert_eq!(json!(view)["schedule"], named);
    assert_eq!(rig.listed(&by_user).await["schedule"], Value::Null);

    rig.restart().await;
    assert_eq!(rig.listed(&view.id).await["schedule"], named);
    assert_eq!(rig.listed(&by_user).await["schedule"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn a_run_opens_a_session() {
    let rig = Rig::new();
    rig.write_script(never_done());
    let run = rig.run_to_new();
    let started = rig.sessions.start_run(run.clone(), FROM_ANOTHER_HUB).await;
    let StartedRun {
        run: view,
        session,
        launch,
    } = started;
    let working = RunView {
        id: run.id.to_string(),
        session: session.clone(),
        state: RunState::Working,
        why: None,
    };
    assert_eq!(view, Ok(working.clone()));
    assert_eq!(rig.state_of_run(&run).await, Ok(working));
    assert!(launch.is_some());
    let opened = rig.listed(&session).await;
    assert_eq!(opened["title"], "Daily work");
    assert_eq!(opened["lead"], Value::Null);
    let schedule = json!({"id": "01JSCHEDULE", "name": "Daily work"});
    assert_eq!(opened["schedule"], schedule);

    let prompt = rig.calls_named("prompt").remove(0);
    let mail = split_mail(prompt["text"].as_str().unwrap()).unwrap();
    let from = json!({"session": "", "title": "Daily work", "agent": "", "machine": "main-pc"});
    let given = json!({"kind": "schedule", "from": from, "text": TEXT});
    assert_eq!(json!(mail), given);
}

#[tokio::test(start_paused = true)]
async fn a_run_goes_to_a_session() {
    let rig = Rig::new();
    let (idle, busy, ended) = (
        rig.create("idle").await,
        rig.create("busy").await,
        rig.create("ended").await,
    );
    for id in [&idle, &busy, &ended] {
        rig.wait_idle(id).await;
    }
    rig.write_resumable(&ended, never_done()).await;
    rig.end(&ended).await;
    rig.tell(&busy, "a turn").await;
    for (at, id) in [&idle, &busy, &ended].into_iter().enumerate() {
        let run = rig.run_to_session(id);
        let view = rig.start(&run).await.unwrap();
        assert_eq!((&view.session, view.state), (id, RunState::Working));
        assert_eq!(rig.times_given(), at + 1);
        let session = rig.listed(id).await;
        assert_eq!(session["state"], "running");
        assert_eq!(session["schedule"], Value::Null);
        assert_eq!(session["unread"], json!({}));
    }
    assert_eq!(rig.list().await.len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_refused_run_keeps_the_session_it_was_for() {
    let rig = Rig::new();
    let (idle, untitled, ended) = (
        rig.create("idle").await,
        rig.quiet().await,
        rig.create("ended").await,
    );
    for id in [&idle, &ended] {
        rig.wait_idle(id).await;
    }
    rig.write_resumable(&ended, never_done()).await;
    rig.end(&ended).await;
    let as_it_is = async |id: &str| {
        let view = rig.items(id).await;
        (view["items"].clone(), view["session"]["title"].clone())
    };
    let assert_kept = async |id: &str, code: &str| {
        let before = as_it_is(id).await;
        rig.assert_refused(&rig.run_to_session(id), code).await;
        assert_eq!(as_it_is(id).await, before, "{code}");
    };

    let broken = json!({"error": {"kind": "spawn", "message": "x"}});
    let history = json!({"items": [], "title": "", "updatedAt": null});
    let of_agent = rig.listed(&ended).await["agentSessionId"].clone();
    let mut script = live(broken, json!({}));
    script["history"][of_agent.as_str().unwrap()] = history;
    rig.write_script(script);
    assert_kept(&ended, "AGENT_START_FAILED").await;
    assert_eq!(rig.listed(&ended).await["state"], "ended");

    let no = json!({"kind": "rejected", "message": "no"});
    let mut script = new_script(json!({
        "prompts": [{"match": "a turn", "steps": [request("q1")]}, {"error": no}],
        "addPrompts": [{"error": no}],
    }));
    script["history"][of_agent.as_str().unwrap()] =
        json!({"items": [], "title": "", "updatedAt": null});
    rig.write_script(script);
    for id in [&idle, &untitled] {
        assert_kept(id, "AGENT_REJECTED").await;
    }
    rig.tell(&idle, "a turn").await;
    rig.wait_request(&idle).await;
    assert_kept(&idle, "AGENT_REJECTED").await;

    rig.sessions.ask_to_stop().await;
    for id in [&idle, &untitled, &ended] {
        assert_kept(id, "HUB_UPDATING").await;
    }
    rig.sessions.go_on().await;
    rig.fill_the_quota().await;
    for id in [&untitled, &ended] {
        assert_kept(id, "QUOTA_PAUSED").await;
    }
}

#[tokio::test(start_paused = true)]
async fn the_same_run_starts_once() {
    let mut rig = Rig::new();
    let slow = json!({"agentSessionId": null, "delayMs": 300});
    rig.write_script(live(slow, json!({"prompts": [{"steps": []}]})));
    let run = rig.run_to_new();
    let ask = async || {
        let started = rig.sessions.start_run(run.clone(), FROM_ANOTHER_HUB).await;
        let launch = started.launch.map(|launch| launch.as_str().to_string());
        (started.run.unwrap().session, launch)
    };
    let (one, two) = tokio::join!(ask(), ask());
    assert!(one.1.is_some());
    assert_eq!(one, two);
    assert_eq!(ask().await, one);
    assert_eq!(rig.times_given(), 1);

    rig.restart().await;
    let again = rig.start(&run).await.unwrap();
    assert_eq!(again.session, one.0);
    assert_eq!(rig.state_of_run(&run).await, Ok(again));
    assert_eq!(rig.list().await.len(), 1);
    assert_eq!(rig.times_given(), 1);
    assert_eq!(rig.calls_named("start").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_refused_run_leaves_nothing() {
    let rig = Rig::new();
    rig.write_script(never_done());
    let new_of = |agent: &str, cwd: &str, model: Option<&str>| {
        rig.run_to(RunTo::New {
            agent_id: agent.to_string(),
            cwd: cwd.to_string(),
            model: model.map(str::to_string),
        })
    };
    let (agent, work) = (rig.fx.ok.id.as_str(), rig.fx.work_str());
    let missing = rig.fx.work.join("missing");
    let good = rig.run_to_new().to;
    for (run, code) in [
        (new_of("x", &work, None), "AGENT_NOT_FOUND"),
        (new_of(&rig.fx.off.id, &work, None), "AGENT_UNAVAILABLE"),
        (new_of(agent, &work, Some("x")), "UNKNOWN_MODEL"),
        (rig.run_to_session("01JNOBODY"), "SESSION_NOT_FOUND"),
    ] {
        rig.assert_refused(&run, code).await;
        let to = good.clone();
        rig.assert_opens_one(&NewRun { to, ..run }).await;
    }

    let run = new_of(agent, &missing.to_string_lossy(), None);
    rig.assert_refused(&run, "CWD_NOT_FOUND").await;
    std::fs::create_dir(&missing).unwrap();
    rig.assert_opens_one(&run).await;

    let run = rig.run_to_new();
    let blank = NewRun {
        text: " \n".to_string(),
        ..run.clone()
    };
    rig.assert_refused(&blank, "EMPTY_PROMPT").await;
    rig.assert_opens_one(&run).await;

    let broken = json!({"agentSessionId": null, "error": {"kind": "spawn", "message": "x"}});
    let refuses = json!({"prompts": [{"error": {"kind": "rejected", "message": "no"}}]});
    for (script, code) in [
        (live(broken, json!({})), "AGENT_START_FAILED"),
        (new_script(refuses), "AGENT_REJECTED"),
    ] {
        let run = rig.run_to_new();
        rig.write_script(script);
        rig.assert_refused(&run, code).await;
        rig.write_script(never_done());
        rig.assert_opens_one(&run).await;
    }

    let run = rig.run_to_new();
    let full = "CREATE TRIGGER full BEFORE INSERT ON session_runs
                BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    rig.fx.conn().execute_batch(full).unwrap();
    rig.assert_refused(&run, "INTERNAL").await;
    rig.fx.conn().execute_batch("DROP TRIGGER full").unwrap();
    rig.assert_opens_one(&run).await;

    let run = rig.run_to_new();
    rig.sessions.ask_to_stop().await;
    rig.assert_refused(&run, "HUB_UPDATING").await;
    rig.sessions.go_on().await;
    rig.assert_opens_one(&run).await;

    let run = rig.run_to_new();
    rig.fill_the_quota().await;
    rig.assert_refused(&run, "QUOTA_PAUSED").await;
    rig.sessions.allow_extra(agent);
    rig.assert_opens_one(&run).await;
}

#[tokio::test(start_paused = true)]
async fn a_session_of_another_hub_takes_no_run() {
    let rig = Rig::new();
    let (agent, work) = (&rig.fx.ok.id, rig.fx.work_str());
    let started = rig
        .sessions
        .create_as(agent, &work, "", FROM_ANOTHER_HUB)
        .await;
    let (view, launch) = started.unwrap();
    rig.write_script(never_done());
    let run = rig.run_to_session(&view.id);
    rig.assert_refused(&run, "STARTED_ELSEWHERE").await;
    let owner = Caller::Elsewhere {
        launch,
        tools: None,
    };
    let given = rig.sessions.start_run(run, owner).await.run.unwrap();
    assert_eq!(given.session, view.id);
    assert_eq!(rig.times_given(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_run_that_is_not_there() {
    let rig = Rig::new();
    rig.write_script(never_done());
    let run = rig.run_to_new();
    let id = run.id.to_string();
    let unknown = SessionError::RunNotFound;
    assert_eq!(rig.state_of_run(&run).await, Err(unknown.clone()));
    assert_eq!(rig.sessions.forget_run(&id).await, Err(unknown.clone()));
    rig.start(&run).await.unwrap();
    assert_eq!(rig.sessions.forget_run(&id).await, Ok(()));
    assert_eq!(rig.state_of_run(&run).await, Err(unknown.clone()));
    assert_eq!(rig.sessions.forget_run(&id).await, Err(unknown));
}

impl Rig {
    async fn assert_ends(&self, sub: &mut Subscription, run: &NewRun, state: &str, why: Value) {
        let event = until_kind(sub, "session.run").await.pop().unwrap();
        let view = self.state_of_run(run).await.unwrap();
        let id = run.id.to_string();
        let ended = json!({"id": id, "session": view.session, "state": state, "why": why});
        assert_eq!(
            (&event["data"], &event["session"]),
            (&ended, &ended["session"])
        );
        assert_eq!(json!(view), ended);
    }

    async fn assert_tells_no_more(&self, sub: &mut Subscription) {
        let (views, _) = self.sessions.list().await.unwrap();
        for view in views {
            if self.sessions.settle(&view.id).await.is_some() {
                sync(&self.sessions, &view.id).await;
            }
        }
        let after = ready_now(sub).await;
        assert!(after.iter().all(|event| event["type"] != "session.run"));
    }

    async fn given_mid_turn(&self, script: Value) -> (String, NewRun) {
        self.write_script(new_script(script));
        let id = self.create("a turn").await;
        self.wait_busy(&id).await;
        let run = self.run_to_session(&id);
        let started = self.start(&run).await.unwrap();
        assert_eq!(started.state, RunState::Working);
        (id, run)
    }
}

fn dropped(reason: Value) -> Value {
    ev(
        "prompt_dropped",
        json!({"promptId": "p2", "reason": reason}),
    )
}

#[tokio::test(start_paused = true)]
async fn how_a_run_ends() {
    for (steps, state, why) in [
        (json!([turn_done()]), "done", Value::Null),
        (json!([turn_failed("boom")]), "failed", json!("boom")),
        (json!([exited(json!("gone"))]), "failed", json!("gone")),
    ] {
        let rig = Rig::new();
        rig.write_script(new_script(on_prompt(steps)));
        let mut sub = subscribe(&rig.sessions).await;
        let run = rig.run_to_new();
        rig.start(&run).await.unwrap();
        rig.assert_ends(&mut sub, &run, state, why).await;
        rig.assert_tells_no_more(&mut sub).await;
    }

    let rig = Rig::new();
    rig.write_script(new_script(on_prompt(json!([nearly_full()]))));
    let mut sub = subscribe(&rig.sessions).await;
    let run = rig.run_to_new();
    let session = rig.start(&run).await.unwrap().session;
    rig.wait_ended(&session).await;
    let why = rig.listed(&session).await["exitReason"].take();
    assert!(why.is_string());
    rig.assert_ends(&mut sub, &run, "failed", why).await;
    rig.assert_tells_no_more(&mut sub).await;

    for how in ["stop", "end", "delete"] {
        let rig = Rig::new();
        rig.write_script(never_done());
        let mut sub = subscribe(&rig.sessions).await;
        let run = rig.run_to_new();
        let session = rig.start(&run).await.unwrap().session;
        rig.wait_busy(&session).await;
        match how {
            "stop" => rig.stop(&session).await,
            "end" => rig.end(&session).await,
            _ => rig.sessions.delete(&session).await.unwrap(),
        }
        rig.assert_ends(&mut sub, &run, "stopped", Value::Null)
            .await;
        rig.assert_tells_no_more(&mut sub).await;
    }

    for (reason, why) in [
        (json!("too long"), "too long"),
        (Value::Null, "The agent did not take it."),
    ] {
        let rig = Rig::new();
        let steps = json!([delay(1000), dropped(reason), turn_done()]);
        let mut script = on_prompt(steps);
        script["addPrompts"] = json!([{"read": "never"}]);
        let mut sub = subscribe(&rig.sessions).await;
        let (_, run) = rig.given_mid_turn(script).await;
        rig.assert_ends(&mut sub, &run, "failed", json!(why)).await;
        rig.assert_tells_no_more(&mut sub).await;
    }

    for unread in ["drop", "defer"] {
        let rig = Rig::new();
        let script = json!({
            "prompts": [{"match": "a turn", "steps": []}, {"steps": [turn_done()]}],
            "addPrompts": [{"read": "never"}],
            "interrupt": {"unread": unread},
        });
        let mut sub = subscribe(&rig.sessions).await;
        let (id, run) = rig.given_mid_turn(script).await;
        rig.stop(&id).await;
        rig.assert_ends(&mut sub, &run, "stopped", Value::Null)
            .await;
        rig.wait_idle(&id).await;
        rig.tell(&id, "next").await;
        rig.wait_idle(&id).await;
        rig.assert_tells_no_more(&mut sub).await;
    }
}

#[tokio::test(start_paused = true)]
async fn one_put_off_without_a_stop_has_failed() {
    let rig = Rig::new();
    let put_off = ev("prompt_deferred", json!({"promptId": "p2"}));
    let steps = json!([delay(1000), put_off, turn_failed("boom")]);
    let script = json!({
        "prompts": [{"match": "a turn", "steps": steps}, {"steps": [turn_done()]}],
        "addPrompts": [{"read": "never"}],
    });
    let mut sub = subscribe(&rig.sessions).await;
    let (id, run) = rig.given_mid_turn(script).await;
    let why = json!("The agent did not take it.");
    rig.assert_ends(&mut sub, &run, "failed", why.clone()).await;
    rig.wait_idle(&id).await;

    let next = rig.run_to_session(&id);
    rig.start(&next).await.unwrap();
    rig.assert_ends(&mut sub, &next, "done", Value::Null).await;
    rig.assert_tells_no_more(&mut sub).await;
    let given = rig.users_items(&id).await;
    let read = given.iter().filter(|item| item["text"] == TEXT);
    assert_eq!(read.count(), 2);
    let failed = rig.state_of_run(&run).await.unwrap();
    assert_eq!((failed.state, json!(failed.why)), (RunState::Failed, why));
}

#[tokio::test(start_paused = true)]
async fn putting_off_the_word_to_go_on_cuts_off_its_runs() {
    let rig = Rig::new();
    let (id, run) = rig.held_run().await;
    let put_off = ev("prompt_deferred", json!({"promptId": "p3"}));
    rig.write_script(new_script(json!({
        "addPrompts": [{"read": "never"}],
        "answers": [{"steps": [put_off, turn_failed("boom")]}],
    })));
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.ask_to_stop().await;
    rig.sessions.go_on().await;
    rig.wait_for_news(NOT_UPDATED).await;
    rig.allow_it(&id).await;
    rig.assert_ends(&mut sub, &run, "cut_off", Value::Null)
        .await;
    rig.assert_tells_no_more(&mut sub).await;
}

#[tokio::test(start_paused = true)]
async fn only_the_turn_that_read_it_counts() {
    let rig = Rig::new();
    let script = json!({
        "prompts": [{"steps": [delay(1000), turn_done()]}],
        "addPrompts": [{"read": "turn", "steps": [delay(1000), turn_done()]}],
    });
    let mut sub = subscribe(&rig.sessions).await;
    let (_, run) = rig.given_mid_turn(script).await;
    let first = until_kind(&mut sub, "session.turn_ended").await;
    assert!(first.iter().all(|event| event["type"] != "session.run"));
    let working = rig.state_of_run(&run).await.unwrap();
    assert_eq!(working.state, RunState::Working);
    rig.assert_ends(&mut sub, &run, "done", Value::Null).await;
}

#[tokio::test(start_paused = true)]
async fn a_run_of_a_worker_is_reported() {
    let rig = Rig::new();
    let worker = rig.worker().await;
    rig.write_resumable(&worker, new_script(on_prompt(json!([turn_done()]))))
        .await;
    rig.end(&worker).await;
    let before = rig.listed(&worker).await["report"].take();
    let mut sub = subscribe(&rig.sessions).await;
    let run = rig.run_to_session(&worker);
    rig.start(&run).await.unwrap();
    rig.assert_ends(&mut sub, &run, "done", Value::Null).await;
    let no = before["no"].as_i64().unwrap() + 1;
    let report = rig.wait_report(&worker, no).await;
    assert_eq!(
        (&report["read"], &report["state"]),
        (&before["read"], &json!("done"))
    );
    assert_eq!(rig.times_given(), 1);
}

const STOP: &str = r#""event":"stop""#;
const NOT_UPDATED: &str = r#""event":"not_updated""#;
const RESTARTED: &str = r#""event":"restarted""#;
const RESTART: Option<StopReason> = Some(StopReason::Restart);

fn held_until_allowed() -> Value {
    json!({
        "prompts": [
            {"match": STOP, "steps": [turn_done()]},
            {"steps": [request("q1")]},
        ],
        "addPrompts": [
            {"match": STOP, "read": "turn", "steps": [turn_done()]},
            {"read": "turn", "steps": [request("q2")]},
        ],
        "answers": [{"steps": [turn_done()]}],
    })
}

impl Rig {
    async fn allow_it(&self, id: &str) {
        let request = self.wait_request(id).await;
        self.answer(id, &request, "allow").await.unwrap();
    }

    async fn assert_works(&self, run: &NewRun) {
        let view = self.state_of_run(run).await.unwrap();
        assert_eq!((view.state, view.why), (RunState::Working, None));
    }

    async fn wait_for_news(&self, event: &str) {
        wait_until("the news", async || {
            let calls = self.calls();
            calls.iter().any(|call| {
                call["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(event))
            })
        })
        .await;
    }

    async fn held_run(&self) -> (String, NewRun) {
        self.write_script(new_script(held_until_allowed()));
        let run = self.run_to_new();
        let id = self.start(&run).await.unwrap().session;
        self.wait_request(&id).await;
        (id, run)
    }

    async fn wound_up_run(&self) -> (String, NewRun) {
        let (id, run) = self.held_run().await;
        self.sessions.ask_to_stop().await;
        self.allow_it(&id).await;
        wait_until("the end of the wind-up", async || {
            self.sessions.waiting().borrow().is_empty()
        })
        .await;
        self.assert_works(&run).await;
        (id, run)
    }

    async fn stop_for(&mut self, reason: Option<StopReason>) {
        self.sessions.shutdown(reason).await;
        let sessions = self.fx.open();
        sessions.expect_returns(&self.fx.data).await;
        sessions.end_cut_off_runs().await;
        self.sessions = Arc::new(sessions);
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_does_not_end_a_run() {
    let mut rig = Rig::new();
    let (id, run) = rig.wound_up_run().await;
    rig.write_resumable(&id, new_script(held_until_allowed()))
        .await;
    rig.stop_for(RESTART).await;
    rig.assert_works(&run).await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.bring_back();
    rig.wait_request(&id).await;
    rig.assert_works(&run).await;
    rig.allow_it(&id).await;
    rig.assert_ends(&mut sub, &run, "done", Value::Null).await;
    assert_eq!(rig.times_given(), 1);

    let rig = Rig::new();
    let (id, run) = rig.wound_up_run().await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.go_on().await;
    rig.wait_request(&id).await;
    rig.assert_works(&run).await;
    rig.allow_it(&id).await;
    rig.assert_ends(&mut sub, &run, "done", Value::Null).await;

    let rig = Rig::new();
    let (id, run) = rig.held_run().await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.ask_to_stop().await;
    rig.sessions.go_on().await;
    rig.allow_it(&id).await;
    until_kind(&mut sub, "session.turn_ended").await;
    rig.assert_works(&run).await;
    rig.assert_ends(&mut sub, &run, "done", Value::Null).await;
    rig.wait_for_news(NOT_UPDATED).await;

    let rig = Rig::new();
    let (id, run) = rig.wound_up_run().await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.stop(&id).await;
    rig.assert_ends(&mut sub, &run, "stopped", Value::Null)
        .await;
    rig.sessions.go_on().await;
    rig.assert_tells_no_more(&mut sub).await;
}

#[tokio::test(start_paused = true)]
async fn an_unread_run_comes_after_the_restart() {
    let mut rig = Rig::new();
    let (id, read) = rig.held_run().await;
    let unread = rig.run_to_session(&id);
    rig.start(&unread).await.unwrap();
    rig.write_resumable(&id, new_script(held_until_allowed()))
        .await;
    rig.stop_for(RESTART).await;
    for run in [&read, &unread] {
        rig.assert_works(run).await;
    }
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.bring_back();
    rig.wait_for_news(RESTARTED).await;
    assert_eq!(rig.times_given(), 3);
    rig.assert_works(&unread).await;
    rig.allow_it(&id).await;
    rig.assert_ends(&mut sub, &unread, "done", Value::Null)
        .await;
    rig.assert_works(&read).await;
    rig.allow_it(&id).await;
    rig.assert_ends(&mut sub, &read, "done", Value::Null).await;
}

#[tokio::test(start_paused = true)]
async fn a_run_that_was_cut_off() {
    let mut rig = Rig::new();
    let (_, run) = rig.held_run().await;
    rig.stop_for(None).await;
    let cut_off = (RunState::CutOff, None);
    let state_of = async |rig: &Rig, run: &NewRun| {
        let view = rig.state_of_run(run).await.unwrap();
        (view.state, view.why)
    };
    assert_eq!(state_of(&rig, &run).await, cut_off);

    let mut rig = Rig::new();
    let (id, run) = rig.held_run().await;
    let of_agent = rig.listed(&id).await["agentSessionId"].clone();
    let broken = json!({"error": {"kind": "spawn", "message": "x"}});
    let mut script = live(broken, json!({}));
    script["history"][of_agent.as_str().unwrap()] =
        json!({"items": [], "title": "", "updatedAt": null});
    rig.write_script(script);
    rig.stop_for(RESTART).await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.bring_back();
    rig.assert_ends(&mut sub, &run, "cut_off", Value::Null)
        .await;

    let mut rig = Rig::new();
    let (id, run) = rig.held_run().await;
    rig.sessions.set_mode(&id, "auto").await.unwrap();
    sync(&rig.sessions, &id).await;
    let mut script = held_until_allowed();
    script["setMode"] = json!({"reply": "reject", "message": "no"});
    rig.write_resumable(&id, new_script(script)).await;
    rig.stop_for(RESTART).await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.sessions.bring_back();
    rig.assert_ends(&mut sub, &run, "cut_off", Value::Null)
        .await;
    assert_eq!(rig.listed(&id).await["state"], "running");

    let rig = Rig::new();
    let (id, run) = rig.wound_up_run().await;
    rig.fill_the_quota().await;
    rig.sessions.go_on().await;
    wait_until("it to be held back", async || {
        rig.listed(&id).await["returnNotes"][0]["kind"] == "quota"
    })
    .await;
    rig.assert_works(&run).await;
    rig.fx.clock.advance(3601);
    let mut sub = subscribe(&rig.sessions).await;
    rig.tell(&id, "mine").await;
    rig.assert_ends(&mut sub, &run, "cut_off", Value::Null)
        .await;
}

#[tokio::test(start_paused = true)]
async fn ending_one_that_is_coming_back_stops_its_runs() {
    let mut rig = Rig::new();
    let (id, read) = rig.held_run().await;
    let unread = rig.run_to_session(&id);
    rig.start(&unread).await.unwrap();
    rig.stop_for(RESTART).await;
    rig.sessions.end(&id).await.unwrap();
    for run in [&read, &unread] {
        let view = rig.state_of_run(run).await.unwrap();
        assert_eq!((view.state, view.why), (RunState::Stopped, None));
    }
}

#[tokio::test(start_paused = true)]
async fn old_runs_go() {
    let rig = Rig::new();
    let day = 24 * 60 * 60;
    let add = |id: &str, state: &str, ended_at: Option<i64>| {
        let sql = "INSERT INTO session_runs (id, session, state, started_at, ended_at)
                   VALUES (?1, '01S', ?2, ?3, ?4)";
        let row = rusqlite::params![id, state, START - 40 * day, ended_at];
        rig.fx.conn().execute(sql, row).unwrap();
    };
    let left = || -> Vec<String> {
        let conn = rig.fx.conn();
        let mut stmt = conn
            .prepare("SELECT id FROM session_runs ORDER BY id")
            .unwrap();
        let ids = stmt.query_map([], |r| r.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    };
    add("old", "done", Some(START - 30 * day - 1));
    add("working", "working", None);
    add("yesterday", "failed", Some(START - day));
    rig.sessions.end_cut_off_runs().await;
    assert_eq!(left(), ["working", "yesterday"]);

    add("old", "done", Some(START - 30 * day - 1));
    let run = rig.run_to_new();
    rig.start(&run).await.unwrap();
    assert_eq!(left(), [&run.id.to_string(), "working", "yesterday"]);
}
