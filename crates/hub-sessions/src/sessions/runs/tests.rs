use std::collections::BTreeSet;
use std::sync::Arc;

use hub_agent_base::session::script::ScriptCall;
use hub_agent_base::session::split_mail;
use hub_live::caller::Owner;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use ulid::Ulid;

use super::{NewRun, RunSchedule, RunTo, RunView, ScheduleName, StartedRun};
use crate::agent_mcp::{AgentMcp, AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
use crate::sessions::live::Opening;
use crate::sessions::live::tests::{live, on_prompt, request, turn_done};
use crate::sessions::tests::START;
use crate::sessions::tests::team::{Rig, nearly_full, new_script};
use crate::sessions::{Caller, SessionError};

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

    fn kept(&self, run: &NewRun) -> Option<(String, bool)> {
        let sql = "SELECT session, given FROM session_runs WHERE id = ?1";
        let read = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?));
        let conn = self.fx.conn();
        let kept = conn.query_row(sql, [run.id.to_string()], read);
        kept.optional().unwrap()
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
        assert_eq!(self.kept(run), None, "{code}");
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
        run: "01JRUN".to_string(),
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
    let named = json!({"id": "01JSCHEDULE", "name": "Daily work", "run": "01JRUN"});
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
    let id = run.id.to_string();
    let expected = RunView {
        id: id.clone(),
        session: session.clone(),
    };
    assert_eq!(view, Ok(expected));
    assert_eq!(rig.kept(&run), Some((session.clone(), true)));
    assert!(launch.is_some());
    let opened = rig.listed(&session).await;
    assert_eq!(opened["title"], "Daily work");
    assert_eq!(opened["lead"], Value::Null);
    let schedule = json!({"id": "01JSCHEDULE", "name": "Daily work", "run": id});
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
        assert_eq!(&view.session, id);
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
async fn a_run_cut_off_while_it_started_is_not_done_again() {
    let mut rig = Rig::new();
    let id = rig.create("idle").await;
    rig.wait_idle(&id).await;
    for run in [rig.run_to_new(), rig.run_to_session(&id)] {
        let sql = "INSERT INTO session_runs (id, session, given, started_at)
                   VALUES (?1, ?2, 0, ?3)";
        let row = rusqlite::params![run.id.to_string(), id, START];
        rig.fx.conn().execute(sql, row).unwrap();
        rig.restart().await;
        for _ in 0..2 {
            let refused = rig.start(&run).await;
            assert_eq!(refused, Err(SessionError::RunCutOff));
        }
        assert_eq!(rig.kept(&run), Some((id.clone(), false)));
    }
    assert_eq!(rig.list().await.len(), 1);
    assert_eq!(rig.times_given(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_run_of_a_worker_is_reported() {
    let rig = Rig::new();
    let worker = rig.worker().await;
    rig.write_resumable(&worker, new_script(on_prompt(json!([turn_done()]))))
        .await;
    rig.end(&worker).await;
    let before = rig.listed(&worker).await["report"].take();
    let run = rig.run_to_session(&worker);
    rig.start(&run).await.unwrap();
    let no = before["no"].as_i64().unwrap() + 1;
    let report = rig.wait_report(&worker, no).await;
    assert_eq!(
        (&report["read"], &report["state"]),
        (&before["read"], &json!("done"))
    );
    assert_eq!(rig.times_given(), 1);
}

struct ReportTool;

#[async_trait::async_trait]
impl AgentTool for ReportTool {
    fn name(&self) -> &'static str {
        "report"
    }

    fn description(&self) -> &'static str {
        "Reports."
    }

    fn input_schema(&self) -> Value {
        json!({"type": "object"})
    }

    fn auto_allow(&self) -> bool {
        true
    }

    fn is_given(&self, ctx: &ToolContext) -> bool {
        ctx.opened_by_schedule
    }

    fn prepare(&self, _ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        Ok(ToolPrep {
            extra_dirs: Vec::new(),
            guide: None,
        })
    }

    async fn call(&self, _ctx: &ToolContext, _args: Value) -> ToolOutcome {
        ToolOutcome::Ok(String::new())
    }
}

impl Rig {
    fn last_was_given_the_report(&self) -> bool {
        let starts = self.fx.driver.calls().into_iter().rev();
        let mut mcps = starts.filter_map(|call| match call {
            ScriptCall::Start { agent_mcp, .. } => Some(agent_mcp),
            _ => None,
        });
        let given = mcps.next().unwrap();
        given.is_some_and(|mcp| mcp.auto_allow == ["report"])
    }
}

#[tokio::test(start_paused = true)]
async fn only_a_session_a_schedule_opened_gets_its_tools() {
    let mut rig = Rig::new();
    let (data, log) = (rig.fx.data.clone(), hub_base::log::Log::new(&rig.fx.data));
    let tools: Vec<Arc<dyn AgentTool>> = vec![Arc::new(ReportTool)];
    let mcp = AgentMcp::new(data, 7801, "0".to_string(), log, tools);
    rig.sessions = Arc::new(rig.fx.open().with_agent_mcp(Arc::new(mcp)));
    let by_user = rig.create("hi").await;
    assert!(!rig.last_was_given_the_report());
    rig.wait_idle(&by_user).await;
    rig.worker().await;
    assert!(!rig.last_was_given_the_report());

    rig.write_script(never_done());
    let opened = rig.start(&rig.run_to_new()).await.unwrap().session;
    assert!(rig.last_was_given_the_report());

    for (id, expected) in [(&by_user, false), (&opened, true)] {
        rig.write_resumable(id, never_done()).await;
        rig.end(id).await;
        let starts = rig.calls_named("start").len();
        rig.start(&rig.run_to_session(id)).await.unwrap();
        assert_eq!(rig.calls_named("start").len(), starts + 1);
        assert_eq!(rig.last_was_given_the_report(), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn old_runs_go() {
    let rig = Rig::new();
    let day = 24 * 60 * 60;
    let add = |id: &str, started_at: i64| {
        let sql = "INSERT INTO session_runs (id, session, given, started_at)
                   VALUES (?1, '01S', 1, ?2)";
        let row = rusqlite::params![id, started_at];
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
    add("old", START - 30 * day - 1);
    add("yesterday", START - day);
    rig.sessions.forget_old_runs().await;
    assert_eq!(left(), ["yesterday"]);

    add("old", START - 30 * day - 1);
    let run = rig.run_to_new();
    rig.start(&run).await.unwrap();
    assert_eq!(left(), [&run.id.to_string(), "yesterday"]);
}
