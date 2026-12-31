use std::collections::BTreeSet;

use serde_json::{Value, json};
use ulid::Ulid;

use super::{NewWorker, StartedWorker, Team};
use crate::sessions::live::tests::{ev, live, on_prompt, ready_now, subscribe, turn_done};
use crate::sessions::tests::team::{Rig, member, nearly_full, new_script, peer, wait_until};
use crate::sessions::{Caller, SessionError, SessionView, Subscription};

const TASK: &str = "Fix the failing tests\nAll of them";
const FROM_ANOTHER_HUB: Caller = Caller::Elsewhere {
    launch: None,
    tools: None,
};

fn team(hub: &str, elsewhere: &[Value]) -> Value {
    json!({"hub": hub, "held": false, "elsewhere": elsewhere})
}

async fn patches(sub: &mut Subscription, id: &str, key: &str) -> Vec<Value> {
    ready_now(sub)
        .await
        .into_iter()
        .filter(|e| e["type"] == "session.patch" && e["session"] == id)
        .map(|mut e| e["data"].take())
        .filter(|data| data.get(key).is_some())
        .collect()
}

impl Rig {
    async fn put_team(
        &self,
        id: &str,
        team: &Value,
        was: Option<&str>,
    ) -> Result<SessionView, SessionError> {
        let team: Option<Team> = serde_json::from_value(team.clone()).unwrap();
        let was = was.map(str::to_string);
        self.sessions.set_team(id, team, was).await
    }

    fn new_worker(&self) -> NewWorker {
        NewWorker {
            agent_id: self.fx.ok.id.clone(),
            cwd: self.fx.work_str(),
            lead: serde_json::from_value(member("01LEADA", "Ship v1")).unwrap(),
            lead_agent: "Boss".to_string(),
            opened_by: serde_json::from_value(peer("01OTHER", "Plan")).unwrap(),
            task: TASK.to_string(),
            title: None,
            model: None,
        }
    }

    async fn start_worker(&self, worker: NewWorker) -> StartedWorker {
        let sessions = &self.sessions;
        sessions
            .start_worker(Ulid::new(), worker, FROM_ANOTHER_HUB)
            .await
    }

    fn agents_running(&self) -> usize {
        let ended = self.calls_named("close").len() + self.calls_named("kill").len();
        self.calls_named("start").len() - ended
    }

    async fn assert_nothing_left(&self, worker: NewWorker, why: SessionError) {
        let (sessions, running) = (self.list().await, self.agents_running());
        let failed = self.start_worker(worker).await.map(|(view, _)| view);
        assert_eq!(failed, Err(why.clone()));
        assert_eq!(self.list().await, sessions, "{why:?}");
        assert_eq!(self.agents_running(), running, "{why:?}");
    }

    fn fill_the_team_tables(&self, id: &str) {
        let sql = format!(
            "INSERT INTO workers (session, lead, lead_hub, lead_title, lead_machine)
             VALUES ('{id}', '01LEADA', '01HUBA', 'x', 'm');
             INSERT INTO teams (lead, hub) VALUES ('{id}', '01HUBA');
             INSERT INTO team_elsewhere (lead, worker, hub, title, machine)
             VALUES ('{id}', '01W1', '01HUBB', 'x', 'm'), ('{id}', '01W2', '01HUBB', 'x', 'm');
             INSERT INTO team_mail (id, session, sender, mail)
             VALUES ('one for {id}', '{id}', '01W1', '{{}}'),
                    ('two for {id}', '{id}', '01W1', '{{}}');"
        );
        self.fx.conn().execute_batch(&sql).unwrap();
    }

    fn team_rows(&self, id: &str) -> [i64; 4] {
        let conn = self.fx.conn();
        [
            "workers WHERE session",
            "teams WHERE lead",
            "team_elsewhere WHERE lead",
            "team_mail WHERE session",
        ]
        .map(|of| {
            let sql = format!("SELECT count(*) FROM {of} = ?1");
            conn.query_row(&sql, [id], |r| r.get(0)).unwrap()
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_lead_is_kept_with_the_worker() {
    let mut rig = Rig::new();
    let (worker, other) = (rig.create("hi").await, rig.create("hi").await);
    let mut sub = subscribe(&rig.sessions).await;
    let (one, two) = (member("01LEADA", "Ship v1"), member("01LEADB", "Ship v2"));
    for (lead, no) in [(&one, 0), (&two, 1), (&Value::Null, 0), (&two, 2)] {
        let report = match lead {
            Value::Null => Value::Null,
            _ => json!({"no": no, "read": no}),
        };
        for sent in [1, 0] {
            let view = json!(rig.put_lead(&worker, lead).await.unwrap());
            assert_eq!((&view["lead"], &view["report"]), (lead, &report));
            assert_eq!(rig.listed(&worker).await["lead"], *lead);
            let patches = patches(&mut sub, &worker, "lead").await;
            assert_eq!(patches.len(), sent, "{patches:?}");
            for patch in patches {
                let expected = json!({"lead": lead, "report": report, "pinnedAt": null});
                assert_eq!(patch, expected);
            }
        }
    }
    assert_eq!(rig.listed(&worker).await["state"], "running");
    assert_eq!(rig.calls_named("start").len(), 2);

    rig.restart().await;
    assert_eq!(rig.listed(&worker).await["lead"], two);
    assert_eq!(rig.listed(&other).await["lead"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn a_worker_is_not_pinned() {
    let rig = Rig::new();
    let worker = rig.create("hi").await;
    let pinned = rig.sessions.set_pinned(&worker, true).await.unwrap();
    assert!(pinned.pinned_at.is_some());
    let mut sub = subscribe(&rig.sessions).await;
    let lead = member("01LEADA", "Ship v1");
    let view = json!(rig.put_lead(&worker, &lead).await.unwrap());
    assert_eq!((&view["lead"], &view["pinnedAt"]), (&lead, &Value::Null));
    assert_eq!(rig.listed(&worker).await["pinnedAt"], Value::Null);
    let mut patches = patches(&mut sub, &worker, "pinnedAt").await;
    patches.retain(|patch| patch["pinnedAt"].is_null());
    assert_eq!(patches.len(), 1, "{patches:?}");
    assert_eq!(patches[0]["lead"], lead);
}

#[tokio::test(start_paused = true)]
async fn leads_that_are_refused() {
    let rig = Rig::new();
    let (worker, other) = (rig.create("hi").await, rig.create("hi").await);
    let elsewhere = member("01LEADA", "Ship v1");
    rig.put_lead(&worker, &elsewhere).await.unwrap();
    let mut third = rig.new_worker();
    third.lead.session = worker.clone();
    rig.assert_nothing_left(third, SessionError::BadLead).await;
    assert_eq!(rig.list().await.len(), 2);
    for (of, lead) in [(&other, &other), (&other, &worker), (&worker, &worker)] {
        let refused = rig.put_lead(of, &member(lead, "x")).await;
        assert_eq!(refused, Err(SessionError::BadLead));
    }
    assert_eq!(rig.listed(&other).await["lead"], Value::Null);
    assert_eq!(rig.listed(&worker).await["lead"], elsewhere);
}

#[tokio::test(start_paused = true)]
async fn only_the_hub_that_runs_a_team_changes_it() {
    let rig = Rig::new();
    let id = rig.create("hi").await;
    let mut sub = subscribe(&rig.sessions).await;
    let taken = Err(SessionError::TeamTaken);
    let shown = async || rig.listed(&id).await["team"].take();

    let first = team("01HUBA", &[member("01W2", "Two"), member("01W1", "One")]);
    assert_eq!(rig.put_team(&id, &first, Some("01HUBA")).await, taken);
    assert_eq!(shown().await, Value::Null);
    let view = rig.put_team(&id, &first, None).await.unwrap();
    assert_eq!(json!(view.team), first);
    assert_eq!(shown().await, first);

    let mut second = team("01HUBB", &[member("01W3", "Three")]);
    second["held"] = json!(true);
    for was in [None, Some("01HUBB")] {
        assert_eq!(rig.put_team(&id, &second, was).await, taken);
        assert_eq!(rig.put_team(&id, &Value::Null, was).await, taken);
    }
    assert_eq!(shown().await, first);
    let view = rig.put_team(&id, &second, Some("01HUBA")).await.unwrap();
    assert_eq!(json!(view.team), second);
    assert_eq!(shown().await, second);

    let (third, fourth) = (team("01HUBC", &[]), team("01HUBD", &[]));
    let (one, other) = tokio::join!(
        rig.put_team(&id, &third, Some("01HUBB")),
        rig.put_team(&id, &fourth, Some("01HUBB")),
    );
    let (won, lost) = match one {
        Ok(_) => (&third, other),
        lost => (&fourth, lost),
    };
    assert_eq!(lost, taken);
    assert_eq!(shown().await, *won);

    let hub = won["hub"].as_str();
    let view = rig.put_team(&id, &Value::Null, hub).await.unwrap();
    assert_eq!(view.team, None);
    assert_eq!(shown().await, Value::Null);
    let patches = patches(&mut sub, &id, "team").await;
    let sent: Vec<Value> = patches.into_iter().map(|mut p| p["team"].take()).collect();
    assert_eq!(sent, [first, second, won.clone(), Value::Null]);

    let nobody = rig.put_team("nobody", &Value::Null, None).await;
    assert_eq!(nobody, Err(SessionError::SessionNotFound));
}

#[tokio::test(start_paused = true)]
async fn a_worker_gets_its_title_and_model() {
    let rig = Rig::new();
    let named = ev("title", json!({"title": "The agent's own"}));
    let steps = on_prompt(json!([named, turn_done()]));
    let models = json!([{"id": "default", "name": "Default"}, {"id": "m-2", "name": "Fast"}]);
    let start = json!({"agentSessionId": null, "models": models});
    rig.write_script(live(start, steps));
    for id_or_name in ["FAST", "M-2"] {
        let before = rig.calls().len();
        let (view, _) = rig
            .start_worker(NewWorker {
                title: Some("My title".to_string()),
                model: Some(id_or_name.to_string()),
                ..rig.new_worker()
            })
            .await
            .unwrap();
        wait_until("the turn to end", async || {
            rig.listed(&view.id).await["attention"] == "done"
        })
        .await;
        assert_eq!(rig.listed(&view.id).await["title"], "My title");
        let calls = rig.calls().split_off(before);
        let names: Vec<_> = calls.iter().map(|call| &call["call"]).collect();
        assert_eq!(names, ["start", "set_model", "prompt"]);
        assert_eq!(calls[1]["model"], "m-2");
    }
    assert_eq!(rig.list().await.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn one_that_fails_leaves_nothing() {
    let rig = Rig::new();
    let missing = rig.fx.work.join("missing").to_string_lossy().into_owned();
    let nowhere = NewWorker {
        cwd: missing.clone(),
        ..rig.new_worker()
    };
    rig.assert_nothing_left(nowhere, SessionError::CwdNotFound(missing))
        .await;
    let of_nobody = NewWorker {
        agent_id: "x".to_string(),
        ..rig.new_worker()
    };
    rig.assert_nothing_left(of_nobody, SessionError::AgentNotFound)
        .await;
    let blank = NewWorker {
        task: " \n".to_string(),
        ..rig.new_worker()
    };
    rig.assert_nothing_left(blank, SessionError::EmptyPrompt)
        .await;
    assert!(rig.calls().is_empty());

    let unknown = NewWorker {
        model: Some("x".to_string()),
        ..rig.new_worker()
    };
    let no_such_model = SessionError::NoSuchModel {
        asked: "x".to_string(),
        known: vec!["Default".to_string(), "Fast".to_string()],
    };
    rig.assert_nothing_left(unknown, no_such_model).await;

    let refuse = json!({"prompts": [{"error": {"kind": "rejected", "message": "no"}}]});
    rig.write_script(new_script(refuse));
    let rejected = SessionError::AgentRejected("no".to_string());
    rig.assert_nothing_left(rig.new_worker(), rejected).await;
    assert_eq!(rig.calls_named("start").len(), 2);

    let broken = json!({"agentSessionId": null, "error": {"kind": "spawn", "message": "x"}});
    rig.write_script(live(broken, json!({})));
    let before = rig.list().await;
    let failed = rig
        .start_worker(rig.new_worker())
        .await
        .map(|(view, _)| view);
    let why = "Couldn't start the CLI: x".to_string();
    assert_eq!(failed, Err(SessionError::AgentStartFailed(why)));
    assert_eq!(rig.list().await, before);
}

#[tokio::test(start_paused = true)]
async fn an_agent_held_back_by_its_quota_gets_no_worker() {
    let rig = Rig::new();
    rig.write_script(new_script(on_prompt(json!([nearly_full()]))));
    let filling = rig.create("hi").await;
    rig.wait_ended(&filling).await;
    rig.assert_nothing_left(rig.new_worker(), SessionError::QuotaPaused)
        .await;
}

#[tokio::test(start_paused = true)]
async fn the_same_id_starts_one() {
    let rig = Rig::new();
    let slow = json!({"agentSessionId": null, "delayMs": 300});
    rig.write_script(live(slow, on_prompt(json!([turn_done()]))));
    let request = Ulid::new();
    let ask = async || {
        let sessions = &rig.sessions;
        let started = sessions.start_worker(request, rig.new_worker(), FROM_ANOTHER_HUB);
        let (view, launch) = started.await.unwrap();
        (view.id, launch.unwrap().as_str().to_string())
    };
    let (one, two) = tokio::join!(ask(), ask());
    assert_eq!(one, two);
    assert_eq!(ask().await, one);
    assert_eq!(rig.list().await.len(), 1);
    assert_eq!(rig.calls_named("start").len(), 1);
    assert_eq!(rig.calls_named("prompt").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn removing_takes_its_rows() {
    let rig = Rig::new();
    let other_agent = rig.fx.add_agent(".claude-2", "Two", true);
    let (stays, deleted) = (rig.create("hi").await, rig.create("hi").await);
    let mut of_the_agent = Vec::new();
    for _ in 0..2 {
        let work = rig.fx.work_str();
        let started = rig.sessions.create(&other_agent.id, &work, "hi").await;
        of_the_agent.push(started.unwrap().id);
    }
    let empty = rig.quiet().await;
    for id in [&stays, &deleted, &of_the_agent[0], &of_the_agent[1], &empty] {
        rig.fill_the_team_tables(id);
        assert_eq!(rig.team_rows(id), [1, 1, 2, 2]);
    }
    let gone = |id: &str| {
        assert_eq!(rig.team_rows(id), [0; 4]);
        assert_eq!(rig.team_rows(&stays), [1, 1, 2, 2]);
    };

    rig.sessions.delete(&deleted).await.unwrap();
    gone(&deleted);

    rig.sessions.remove_agent(&other_agent.id).await.unwrap();
    of_the_agent.iter().for_each(|id| gone(id));

    let left: BTreeSet<String> = rig.fx.rows().into_iter().map(|row| row.0).collect();
    assert_eq!(left, BTreeSet::from([stays.clone(), empty.clone()]));
    rig.sessions.resume(&stays, Some(&empty)).await.unwrap();
    wait_until("the empty session to go", async || {
        rig.list().await.len() == 1
    })
    .await;
    gone(&empty);
}
