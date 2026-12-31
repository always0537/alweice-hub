use std::time::Duration;

use hub_agent_base::session::script::ScriptCall;
use hub_agent_base::session::split_mail;
use serde_json::{Value, json};
use ulid::Ulid;

use super::*;
use crate::sessions::live_tests::{
    delay, ev, live, prompts_sent, request, subscribe, turn_done, until,
};
use crate::sessions::tests::{Fixture, S1, S2, START};
use crate::sessions::{NewWorker, NoticeKind, SessionState, Subscription, Team, TeamMember};

const POLL: Duration = Duration::from_millis(10);

fn answering() -> Value {
    let answers = json!([
        ev("text", json!({"messageId": "m1", "delta": "All pass"})),
        turn_done()
    ]);
    live(
        json!({"agentSessionId": null}),
        json!({ "prompts": [{ "steps": answers }] }),
    )
}

fn member(id: &str) -> TeamMember {
    TeamMember {
        session: id.to_string(),
        hub: "01HUB".to_string(),
        title: "Ship".to_string(),
        machine: "PC".to_string(),
    }
}

async fn until_idle(sub: &mut Subscription, id: &str) {
    until(sub, "session.turn_ended", |event| event["session"] == id).await;
}

async fn put_under(sessions: &Sessions, worker: &str, lead: &str) {
    let lead_of = Some(member(lead));
    sessions.set_lead(worker, lead_of).await.unwrap();
    let team = Team {
        hub: "01HUB".to_string(),
        held: false,
        elsewhere: Vec::new(),
    };
    let view = view_of(sessions, lead).await;
    let was = view.team.map(|team| team.hub);
    sessions.set_team(lead, Some(team), was).await.unwrap();
}

async fn view_of(sessions: &Sessions, id: &str) -> crate::sessions::SessionView {
    let (all, _) = sessions.list().await.unwrap();
    all.into_iter().find(|view| view.id == id).expect("listed")
}

fn removals_told(fx: &Fixture) -> Vec<Mail> {
    let mails = prompts_sent(fx)
        .into_iter()
        .filter_map(|text| split_mail(&text));
    let is_removal = |mail: &Mail| {
        let report = mail.report.as_ref();
        report.is_some_and(|report| {
            report.state
                == ReportState::Left {
                    how: LeftHow::Removed,
                }
        })
    };
    mails.filter(is_removal).collect()
}

fn kept_for(fx: &Fixture, lead: &str) -> Vec<String> {
    let conn = fx.conn();
    let mut stmt = conn
        .prepare("SELECT id FROM team_mail WHERE session = ?1 ORDER BY seq")
        .unwrap();
    let ids = stmt.query_map([lead], |r| r.get(0)).unwrap();
    ids.map(Result::unwrap).collect()
}

async fn poll_until(what: &str, holds: impl Fn() -> bool) {
    for _ in 0..2_000 {
        if holds() {
            return;
        }
        tokio::time::sleep(POLL).await;
    }
    panic!("{what}");
}

#[tokio::test]
async fn a_lead_here_is_told_once_of_the_worker_removed() {
    let fx = Fixture::new();
    fx.write_script(answering());
    let sessions = fx.open().with_computer_name("OFFICE-PC".to_string());
    let mut sub = subscribe(&sessions).await;
    let lead = fx.create(&sessions, "lead").await;
    until_idle(&mut sub, &lead).await;
    let worker = fx.create(&sessions, "Fix tests").await;
    until_idle(&mut sub, &worker).await;
    put_under(&sessions, &worker, &lead).await;

    sessions.delete(&worker).await.unwrap();
    poll_until("the lead to be told", || !removals_told(&fx).is_empty()).await;
    until_idle(&mut sub, &lead).await;
    let told = removals_told(&fx);
    assert_eq!(told.len(), 1);
    let from = json!({"session": worker, "title": "Fix tests", "agent": "work",
                      "machine": "OFFICE-PC"});
    assert_eq!(json!(told[0].from), from);
    assert_eq!(told[0].text, "All pass");
    assert_eq!(view_of(&sessions, &lead).await.team, None);
}

#[tokio::test]
async fn a_lead_that_ended_is_told_with_its_next_message() {
    let fx = Fixture::new();
    fx.add_row("01L", &fx.ok, S1, "lead", START);
    fx.add_row("01W", &fx.ok, S2, "worker", START);
    let sessions = fx.open();
    put_under(&sessions, "01W", "01L").await;
    sessions.delete("01W").await.unwrap();
    poll_until("the mail to be kept", || {
        kept_for(&fx, "01L") == ["01W:removed"]
    })
    .await;
    let started = |call: &ScriptCall| matches!(call, ScriptCall::Start { .. });
    assert!(!fx.driver.calls().iter().any(started));
}

#[tokio::test]
async fn removing_the_agent_of_two_workers_tells_both_leads() {
    let fx = Fixture::new();
    let other = fx.add_agent(".claude-more", "more", true);
    fx.add_row("01L", &fx.ok, "l1", "lead", START);
    fx.add_row("01M", &fx.ok, "l2", "lead", START);
    fx.add_row("01W", &other, "w1", "worker", START);
    fx.add_row("01V", &other, "w2", "worker", START);
    fx.add_row("01X", &other, "x1", "lead", START);
    fx.add_row("01Y", &other, "x2", "worker of its own", START);
    let sessions = fx.open();
    put_under(&sessions, "01W", "01L").await;
    put_under(&sessions, "01V", "01M").await;
    put_under(&sessions, "01Y", "01X").await;
    sessions.remove_agent(&other.id).await.unwrap();
    poll_until("both to be told", || {
        kept_for(&fx, "01L") == ["01W:removed"] && kept_for(&fx, "01M") == ["01V:removed"]
    })
    .await;
    for lead in ["01L", "01M"] {
        assert_eq!(view_of(&sessions, lead).await.team, None);
    }
    assert_eq!(kept_for(&fx, "01X"), Vec::<String>::new());
}

#[tokio::test]
async fn a_team_with_another_worker_stays() {
    let fx = Fixture::new();
    for (id, of_agent) in [("01L", S1), ("01W", S2), ("01V", "v")] {
        fx.add_row(id, &fx.ok, of_agent, id, START);
    }
    let sessions = fx.open();
    put_under(&sessions, "01W", "01L").await;
    put_under(&sessions, "01V", "01L").await;
    sessions.delete("01W").await.unwrap();
    poll_until("the mail to be kept", || {
        kept_for(&fx, "01L") == ["01W:removed"]
    })
    .await;
    assert!(view_of(&sessions, "01L").await.team.is_some());
}

fn with_no_such_model(fx: &Fixture) -> NewWorker {
    let lead = MailFrom {
        session: "01L".to_string(),
        title: "Ship".to_string(),
        agent: "work".to_string(),
        machine: "PC".to_string(),
    };
    NewWorker {
        agent_id: fx.ok.id.clone(),
        cwd: fx.work_str(),
        lead: member("01L"),
        lead_agent: "work".to_string(),
        opened_by: lead,
        task: "Fix the tests".to_string(),
        title: None,
        model: Some("nope".to_string()),
    }
}

#[tokio::test]
async fn a_worker_that_failed_to_start_never_left() {
    let fx = Fixture::new();
    fx.add_row("01L", &fx.ok, S1, "lead", START);
    fx.add_row("01W", &fx.ok, S2, "worker", START);
    fx.write_script(answering());
    let sessions = fx.open();
    put_under(&sessions, "01W", "01L").await;
    let started = sessions.start_worker(Ulid::new(), with_no_such_model(&fx), Caller::Here);
    assert!(started.await.is_err());
    sessions.delete("01W").await.unwrap();
    poll_until("the mail to be kept", || !kept_for(&fx, "01L").is_empty()).await;
    assert_eq!(kept_for(&fx, "01L"), ["01W:removed"]);
}

async fn no_longer_led(sessions: &Sessions, sub: &mut Subscription, workers: &[&str]) {
    let mut left = workers.to_vec();
    while !left.is_empty() {
        let is_free = |event: &Value| event["data"].get("lead") == Some(&Value::Null);
        let events = until(sub, "session.patch", is_free).await;
        let id = events.last().unwrap()["session"].clone();
        left.retain(|worker| id != *worker);
    }
    for id in workers {
        let view = view_of(sessions, id).await;
        assert_eq!((view.lead, view.report), (None, None), "{id}");
    }
}

#[tokio::test]
async fn the_workers_of_a_removed_lead_go_on_without_it() {
    let fx = Fixture::new();
    fx.add_row("01L", &fx.ok, S1, "lead", START);
    fx.add_row("01E", &fx.ok, S2, "ended", START);
    fx.add_row("01M", &fx.ok, "m", "another lead", START);
    fx.add_row("01O", &fx.ok, "o", "of another team", START);
    let prompts = json!([
        {"match": "ask", "steps": [request("r1"), delay(1_000_000)]},
        {"steps": [delay(1_000_000)]},
    ]);
    let start = json!({"agentSessionId": null});
    fx.write_script(live(start, json!({ "prompts": prompts })));
    let (tx, mut notices) = tokio::sync::mpsc::unbounded_channel();
    let sessions = fx.open().with_notices(tx);
    let mut sub = subscribe(&sessions).await;
    let works = fx.create(&sessions, "work").await;
    let asks = fx.create(&sessions, "ask").await;
    until(&mut sub, "session.request", |event| {
        event["session"] == asks
    })
    .await;
    for worker in ["01E", &works, &asks] {
        put_under(&sessions, worker, "01L").await;
    }
    put_under(&sessions, "01O", "01M").await;
    assert_eq!(view_of(&sessions, &asks).await.asks.len(), 1);
    let mut sub = subscribe(&sessions).await;
    while notices.try_recv().is_ok() {}

    sessions.delete("01L").await.unwrap();
    no_longer_led(&sessions, &mut sub, &["01E", &works, &asks]).await;
    assert!(view_of(&sessions, &works).await.turn_running);
    let asking = view_of(&sessions, &asks).await;
    assert_eq!((asking.state, asking.asks), (SessionState::Waiting, vec![]));
    let notice = notices.recv().await.unwrap();
    assert_eq!((notice.session, notice.kind), (asks, NoticeKind::NeedsYou));
    let lead = view_of(&sessions, "01O").await.lead.unwrap();
    assert_eq!(lead.session, "01M");
}

#[tokio::test]
async fn a_worker_another_hub_runs_is_left_to_that_hub() {
    let fx = Fixture::new();
    let other = fx.add_agent(".claude-more", "more", true);
    fx.add_row("01L", &other, "l", "lead", START);
    fx.add_row("01A", &fx.ok, S1, "theirs", START);
    fx.add_row("01B", &fx.ok, S2, "ours", START);
    let mut script = answering();
    script["history"] = json!({ S1: { "items": [] } });
    fx.write_script(script);
    let sessions = fx.open();
    put_under(&sessions, "01A", "01L").await;
    put_under(&sessions, "01B", "01L").await;
    let another_hub = Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let resumed = sessions.resume_as("01A", None, another_hub).await;
    resumed.unwrap();
    let mut sub = subscribe(&sessions).await;
    sessions.remove_agent(&other.id).await.unwrap();
    no_longer_led(&sessions, &mut sub, &["01B"]).await;
    let lead = view_of(&sessions, "01A").await.lead.unwrap();
    assert_eq!(lead.session, "01L");
}

#[tokio::test]
async fn one_that_is_added_back_is_in_no_team() {
    let fx = Fixture::new();
    for (id, of_agent) in [("01L", S1), ("01W", S2), ("01V", "v")] {
        fx.add_row(id, &fx.ok, of_agent, id, START);
    }
    let found = json!([{"agentSessionId": S1, "title": "lead", "updatedAt": START},
                       {"agentSessionId": S2, "title": "worker", "updatedAt": START}]);
    let mut script = answering();
    script["existing"] = found;
    fx.write_script(script);
    let sessions = fx.open();
    put_under(&sessions, "01W", "01L").await;
    put_under(&sessions, "01V", "01L").await;
    for id in ["01W", "01L"] {
        sessions.delete(id).await.unwrap();
    }
    for of_agent in [S1, S2] {
        let cwd = fx.work_str();
        let back = sessions.import(&fx.ok.id, of_agent, &cwd, None).await;
        let back = back.unwrap();
        assert_eq!((back.lead, back.team, back.report), (None, None, None));
    }
}

#[tokio::test]
async fn a_report_the_agent_refuses_waits_for_the_next_message() {
    let fx = Fixture::new();
    fx.add_row("01W", &fx.ok, S2, "worker", START);
    let refusing = json!({"prompts": [{"error": {"kind": "rejected", "message": "busy"}}]});
    fx.write_script(live(json!({"agentSessionId": null}), refusing));
    let sessions = fx.open();
    let lead = fx.create(&sessions, "").await;
    put_under(&sessions, "01W", &lead).await;
    let mut sub = subscribe(&sessions).await;
    sessions.delete("01W").await.unwrap();
    let is_kept = |event: &Value| event["data"]["why"] == "later";
    until(&mut sub, "session.team_mail", is_kept).await;
    assert_eq!(removals_told(&fx).len(), 1);
    assert_eq!(kept_for(&fx, &lead), ["01W:removed"]);
}

#[tokio::test]
async fn who_led_it_is_forgotten_once_it_has_left() {
    let fx = Fixture::new();
    for (id, of_agent) in [("01L", S1), ("01W", S2), ("01M", "m")] {
        fx.add_row(id, &fx.ok, of_agent, id, START);
    }
    let sessions = fx.open();
    let from_lead = |id: &str| {
        let from = MailFrom {
            session: "01L".to_string(),
            title: "Ship".to_string(),
            agent: "work".to_string(),
            machine: "PC".to_string(),
        };
        TeamMail {
            id: id.to_string(),
            mail: Mail {
                kind: Some(MailKind::Lead),
                ..Mail::new(from, "hi")
            },
            wake: false,
            start: false,
        }
    };
    put_under(&sessions, "01W", "01L").await;
    for id in ["01W:1:lead:A", "01MAIL"] {
        let (kept, _) = sessions.team_mail("01W", from_lead(id), Caller::Here).await;
        kept.unwrap();
    }
    put_under(&sessions, "01W", "01L").await;
    assert_eq!(kept_for(&fx, "01W"), ["01W:1:lead:A", "01MAIL"]);
    let left = sessions.set_lead("01W", None).await.unwrap();
    assert_eq!(kept_for(&fx, "01W"), ["01MAIL"]);
    assert_eq!(left.unread["01L"], 1);
}

#[tokio::test]
async fn the_end_of_a_worker_that_is_removed_is_no_result_to_read() {
    let fx = Fixture::new();
    let other = fx.add_agent(".claude-more", "more", true);
    fx.add_row("01L", &fx.ok, S1, "lead", START);
    fx.write_script(live(
        json!({"agentSessionId": null}),
        json!({ "prompts": [{ "steps": [delay(1_000_000)] }] }),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let started = sessions.start_worker(Ulid::new(), with_no_such_model(&fx), Caller::Here);
    assert!(started.await.is_err());

    let on_agents = [fx.ok.id.clone(), other.id.clone()];
    for (is_agents, agent_id) in [false, true].into_iter().zip(on_agents) {
        let worker = NewWorker {
            agent_id: agent_id.clone(),
            model: None,
            ..with_no_such_model(&fx)
        };
        let started = sessions.start_worker(Ulid::new(), worker, Caller::Here);
        let (worker, _) = started.await.unwrap();
        if is_agents {
            sessions.remove_agent(&agent_id).await.unwrap();
        } else {
            sessions.delete(&worker.id).await.unwrap();
        }
    }
    let mut removed = 0;
    let mut counted = 0;
    while removed < 3 {
        for event in until(&mut sub, "session.removed", |_| true).await {
            removed += usize::from(event["type"] == "session.removed");
            let report = &event["data"]["report"];
            if event["type"] == "session.patch" && report["no"].is_i64() {
                counted += 1;
                assert_eq!(report["no"], report["read"], "{event}");
            }
        }
    }
    assert_eq!(counted, 3);
}
