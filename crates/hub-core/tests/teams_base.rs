#![cfg(feature = "test-hooks")]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use common::live::{create_body, delay, ev, list, turn_done, wait_until, work_text};
use common::machines::{connect_hub, connect_route, hub_id, route_to, test_row, with_token};
use common::messages::{Hub, hub, hub_with, id};
use common::remote::{Answer, FakeRemote, Seen, fake_remote, fake_remote_holding};
use hub_agent::session::{Mail, MailFrom};
use hub_core::machines::Route;
use hub_teams::Waits;
use hub_teams::act::{ActError, LeadAnswer, LeadOfWorker, MailState, NewWorker, Task, TeamMail};
use hub_teams::acting::{Acting, Place};
use hub_teams::session::{HandedBy, Member, Session, Team};
use serde_json::{Value, json};
use ulid::Ulid;

const LAUNCH: &str = "x-alweice-launch";
const NOT_FOR_TEAMS: [&str; 4] = [
    "/api/sessions",
    "/api/terminals",
    "/api/quotas",
    "/api/events",
];

fn act<T>(hub: &Hub, doing: impl AsyncFnOnce(&Acting) -> T) -> T {
    let teams = hub.c.teams();
    hub.c.rt.block_on(doing(teams.acting()))
}

fn member(session: &str, hub: &str) -> Member {
    Member {
        session: session.to_string(),
        hub: hub.to_string(),
        title: "Ship v1".to_string(),
        machine: "OFFICE-PC".to_string(),
    }
}

fn boss() -> MailFrom {
    MailFrom {
        session: "01LEAD".to_string(),
        title: "Ship v1".to_string(),
        agent: "Boss".to_string(),
        machine: "OFFICE-PC".to_string(),
    }
}

fn new_worker(there: &Hub, text: &str) -> NewWorker {
    NewWorker {
        id: Ulid::new(),
        agent_id: there.agent.clone(),
        cwd: work_text(&there.c),
        lead: LeadOfWorker {
            member: member("01LEAD", "01HUB"),
            agent: "Boss".to_string(),
        },
        task: Task {
            from: boss(),
            text: text.to_string(),
        },
        title: Some("  Fix tests ".to_string()),
        model: None,
    }
}

fn mail(id: &str, text: &str) -> TeamMail {
    TeamMail {
        id: id.to_string(),
        mail: Mail::new(boss(), text),
        wake: true,
        start: false,
    }
}

fn asking_script(there: &Hub, resumable: &[&Value]) {
    let once = json!([{"id": "allow", "label": "Allow", "role": "once"},
                      {"id": "deny", "label": "Deny"}]);
    let asked = json!({"requestId": "q1", "kind": "permission", "title": "git push",
                       "body": null, "options": once});
    let rules = json!({
        "prompts": [
            {"match": "PUSH IT", "steps": [ev("request", asked)]},
            {"match": "TAKE LONG", "steps": [delay(1_000_000)]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
    });
    there.script(json!({}), rules, resumable);
}

struct Acts<'a> {
    from: &'a Hub,
    machine: &'a str,
    there: &'a Hub,
}

impl Acts<'_> {
    fn at(&self, session: &Session) -> Place {
        Place::new(self.machine, &session.id)
    }

    fn view(&self, session: &Session) -> Value {
        self.there.listed(&json!({ "id": session.id }))
    }

    fn wait(&self, what: &str, session: &Session, holds: impl Fn(&Value) -> bool) {
        wait_until(what, || holds(&self.view(session)));
    }

    fn done<T>(&self, doing: impl AsyncFnOnce(&Acting) -> Result<T, ActError>) -> T {
        act(self.from, doing).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn texts(&self, session: &Session) -> Vec<String> {
        let given = self.there.given(&self.view(session)).into_iter();
        given.map(|(_, text)| text).collect()
    }

    fn worker(&self) -> Session {
        let worker = new_worker(self.there, "the task");
        let started = self.done(async |acting| acting.create(self.machine, worker).await);
        assert_eq!(started.title, "Fix tests");
        assert_eq!(started.lead, Some(member("01LEAD", "01HUB")));
        let view = self.view(&started);
        assert_eq!(view["lead"], json!(member("01LEAD", "01HUB")));
        assert!(self.texts(&started)[0].ends_with("the task"));
        self.wait("the report", &started, |view| view["report"]["no"] == 1);
        started
    }

    fn reports_and_mail(&self, worker: &Session) {
        let at = self.at(worker);
        let report = self.done(async |acting| acting.report(&at).await);
        assert_eq!((report.no, report.read), (1, 0));
        assert_eq!(report.state.as_deref(), Some("done"));
        self.done(async |acting| acting.read(&at, 1).await);
        assert_eq!(self.view(worker)["report"], json!({"no": 1, "read": 1}));

        let status = self.done(async |acting| acting.mail(&at, mail("m1", "and then")).await);
        assert_eq!(status.id, "m1");
        self.wait("the next report", worker, |view| view["report"]["no"] == 2);
        assert!(self.texts(worker)[1].ends_with("and then"));
    }

    fn requests(&self, worker: &Session) {
        let at = self.at(worker);
        self.done(async |acting| acting.mail(&at, mail("m2", "PUSH IT")).await);
        self.wait("the request", worker, |view| {
            view["asks"][0]["to"] == "lead"
        });
        let request = self.view(worker)["asks"][0]["requestId"].clone();
        let request = request.as_str().unwrap();
        let note = Some("Is that OK?".to_string());
        self.done(async |acting| acting.ask_user(&at, request, HandedBy::Lead, note).await);
        let ask = self.view(worker)["asks"][0].take();
        assert_eq!((&ask["to"], &ask["by"]), (&json!("user"), &json!("lead")));
        assert_eq!(ask["note"], "Is that OK?");
        self.done(async |acting| acting.answer(&at, request, LeadAnswer::Allow).await);
        self.wait("the answer", worker, |view| {
            view["asks"][0]["outcome"]["label"] == "Lead allowed"
        });
        let answers = LeadAnswer::Answers(BTreeMap::new());
        let again = act(self.from, async |acting| {
            acting.answer(&at, request, answers).await
        });
        assert_eq!(again, Err(refused("ALREADY_ANSWERED", "Already answered.")));
        self.wait("the end", worker, |view| view["report"]["no"] == 3);
    }

    fn stop_and_places(&self, worker: &Session) {
        let at = self.at(worker);
        self.done(async |acting| acting.mail(&at, mail("m3", "TAKE LONG")).await);
        self.wait("the turn", worker, |view| view["turnRunning"] == true);
        self.done(async |acting| acting.stop(&at).await);
        self.wait("the stop", worker, |view| {
            view["turnRunning"] == false && view["report"] == json!({"no": 4, "read": 4})
        });

        let other = member("01OTHER", "01HUB");
        let given = other.clone();
        let view = self.done(async |acting| acting.set_lead(&at, Some(given)).await);
        assert_eq!(view.lead, Some(other.clone()));
        assert_eq!(self.view(worker)["lead"], json!(other));
        let view = self.done(async |acting| acting.set_lead(&at, None).await);
        assert_eq!((view.lead, view.report), (None, None));

        let team = Team {
            hub: "01HUB".to_string(),
            held: false,
            elsewhere: vec![other],
        };
        let set = async |was: Option<&str>| {
            let (given, was) = (Some(team.clone()), was.map(str::to_string));
            self.from.c.teams().acting().set_team(&at, given, was).await
        };
        let view = self.from.c.rt.block_on(set(None)).unwrap();
        assert_eq!(view.team, Some(team.clone()));
        assert_eq!(self.view(worker)["team"], json!(team));
        let taken = refused("TEAM_TAKEN", "Another Hub runs this team now.");
        assert_eq!(self.from.c.rt.block_on(set(Some("01HUC"))), Err(taken));
    }

    fn end_resume_and_remove(&self, worker: &Session) {
        let at = self.at(worker);
        let whole = self.view(worker);
        self.done(async |acting| acting.end(&at).await);
        self.wait("the end", worker, |view| view["state"] == "ended");
        asking_script(self.there, &[&whole]);
        let path = format!("/api/sessions/{}/team/report", worker.id);
        let told = with_token(&self.there.c, "GET", &path, None).json();
        let report = self.done(async |acting| acting.report(&at).await);
        assert_eq!(Ok(report), serde_json::from_value(told).map_err(|_| ()));

        let view = self.done(async |acting| acting.resume(&at).await);
        assert_eq!(view.id, worker.id);
        self.wait("the resume", worker, |view| view["state"] == "running");
        self.done(async |acting| acting.mail(&at, mail("m4", "again")).await);
        self.done(async |acting| acting.remove(&at).await);
        assert!(list(&self.there.c).iter().all(|s| s["id"] != worker.id));
        let gone = act(self.from, async |acting| acting.report(&at).await);
        assert_eq!(
            gone,
            Err(refused("SESSION_NOT_FOUND", "Session not found."))
        );
    }

    fn whole_lists(&self) {
        let (another, _) = self.there.start_launched();
        let at = Place::new(self.machine, id(&another));
        let told = act(self.from, async |acting| acting.stop(&at).await);
        let elsewhere = "This session was started by another Hub.";
        assert_eq!(told, Err(refused("STARTED_ELSEWHERE", elsewhere)));
        self.done(async |acting| acting.take_over(&at).await);
        self.done(async |acting| acting.stop(&at).await);

        let side = act(self.from, async |acting| acting.on(self.machine)).unwrap();
        let listed = self.from.c.rt.block_on(side.list()).unwrap();
        let whole = with_token(&self.there.c, "GET", "/api/sessions", None).json();
        assert_eq!(listed.run, whole["run"]);
        let ids = |views: &Value| -> Vec<Value> {
            let views = views.as_array().unwrap().iter();
            views.map(|view| view["id"].clone()).collect()
        };
        let listed: Vec<Value> = listed.sessions.iter().map(|s| json!(s.id)).collect();
        assert_eq!(listed, ids(&whole["sessions"]));

        let quotas = || self.from.c.rt.block_on(side.quotas()).unwrap().agents;
        wait_until("the quota of the agent", || !quotas().is_empty());
        assert_eq!(quotas()[0].agent_id, self.there.agent);
        self.done(async |acting| acting.remove_agent(self.machine, &self.there.agent).await);
        assert_eq!(list(&self.there.c), Vec::<Value>::new());
        let agents = with_token(&self.there.c, "GET", "/api/agents", None).json();
        assert_eq!(agents["agents"], json!([]));
    }

    fn every_one(&self) {
        asking_script(self.there, &[]);
        let worker = self.worker();
        self.reports_and_mail(&worker);
        self.requests(&worker);
        self.stop_and_places(&worker);
        self.end_resume_and_remove(&worker);
        self.whole_lists();
    }
}

fn refused(code: &str, message: &str) -> ActError {
    ActError::refused(code, message)
}

#[test]
fn a_session_here_is_acted_on_as_through_its_endpoints() {
    let a = hub();
    let here = Acts {
        from: &a,
        machine: "local",
        there: &a,
    };
    here.every_one();
}

#[test]
fn a_worker_opened_here_is_this_hubs_own() {
    let a = hub();
    let worker = new_worker(&a, "hi");
    let started = act(&a, async |acting| acting.create("local", worker).await).unwrap();
    assert_eq!(started.owner.as_deref(), Some("self"));
    assert_eq!(a.listed(&json!({ "id": started.id }))["owner"], "self");
}

#[test]
fn a_session_on_another_machine_is_acted_on_the_same_way() {
    let (a, b) = (hub(), hub());
    connect_hub(&a.c, "b", &b.c);
    let there = Acts {
        from: &a,
        machine: "b",
        there: &b,
    };
    there.every_one();
}

fn features_before_teams() -> Vec<&'static str> {
    let mut features = hub_core::hub::FEATURES.to_vec();
    features.retain(|feature| *feature != "session-teams");
    features
}

fn connect_fake(a: &Hub, fake: &FakeRemote, features: &[&str]) {
    let machines = a.c.machines();
    let route = route_to(fake.port, &fake.token);
    let connecting = machines.connect_with_for_test(test_row("b"), route, features);
    a.c.rt.block_on(connecting);
}

fn for_teams(fake: &FakeRemote) -> Vec<Seen> {
    let mut seen = fake.seen();
    seen.retain(|seen| !NOT_FOR_TEAMS.contains(&seen.path.as_str()));
    seen
}

fn s1() -> Place {
    Place::new("b", "S1")
}

#[test]
fn each_request_shows_the_launch_the_machine_gave_last() {
    let a = hub();
    let fake = fake_remote(
        &a.c,
        Arc::new(|seen, _| {
            let mut answer = Answer::json(200, r#"{"id":"S1"}"#);
            let launch = match seen.path.as_str() {
                "/api/team-sessions" => "S1:first",
                "/api/sessions/S1/take-over" => "S1:second",
                "/api/sessions/S1/resume" => "S1:third",
                _ => return answer,
            };
            answer.headers.push((LAUNCH, launch.to_string()));
            answer
        }),
    );
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    act(&a, async |acting| {
        acting.create("b", new_worker(&a, "hi")).await.unwrap();
        acting.stop(&s1()).await.unwrap();
        acting.take_over(&s1()).await.unwrap();
        acting.set_lead(&s1(), None).await.unwrap();
        acting.resume(&s1()).await.unwrap();
        acting.end(&s1()).await.unwrap();
        acting.remove(&s1()).await.unwrap();
        acting.remove_agent("b", "A1").await.unwrap();
    });
    let seen: Vec<_> = for_teams(&fake)
        .into_iter()
        .map(|seen| {
            let launch = seen.header(LAUNCH).unwrap_or_default().to_string();
            (format!("{} {}", seen.method, seen.path), launch)
        })
        .collect();
    let expected = [
        ("POST /api/team-sessions", ""),
        ("POST /api/sessions/S1/team/stop", "first"),
        ("POST /api/sessions/S1/take-over", "first"),
        ("PUT /api/sessions/S1/team/lead", "second"),
        ("POST /api/sessions/S1/resume", "second"),
        ("POST /api/sessions/S1/team/end", "third"),
        ("DELETE /api/sessions/S1", "third"),
        ("DELETE /api/agents/A1", ""),
    ]
    .map(|(what, launch)| (what.to_string(), launch.to_string()));
    assert_eq!(seen, expected);
}

#[test]
fn a_machine_out_of_reach_is_sent_nothing() {
    let a = hub();
    let fake = fake_remote(&a.c, Arc::new(|_, _| Answer::json(200, r#"{"id":"S1"}"#)));
    let offline = Err(ActError::Offline {
        machine: "box-b".to_string(),
    });
    for route in [Route::Offline, Route::Incompatible] {
        connect_route(&a.c, "b", route);
        assert_eq!(act(&a, async |acting| acting.stop(&s1()).await), offline);
        let resumed = act(&a, async |acting| acting.resume(&s1()).await);
        assert_eq!(resumed.map(|_| ()), offline);
    }
    let nowhere = route_to(common::machines::free_port(), "token");
    let machines = a.c.machines();
    let features = hub_core::hub::FEATURES;
    let connecting = machines.connect_with_for_test(test_row("b"), nowhere, features);
    a.c.rt.block_on(connecting);
    assert_eq!(act(&a, async |acting| acting.stop(&s1()).await), offline);

    connect_fake(&a, &fake, &features_before_teams());
    let old = refused("UPDATE_NEEDED", "Update Alweice Hub on box-b first.");
    let created = act(&a, async |acting| {
        acting.create("b", new_worker(&a, "hi")).await
    });
    assert_eq!(created, Err(old.clone()));
    let told = act(&a, async |acting| acting.stop(&s1()).await);
    assert_eq!(told, Err(old));
    assert!(for_teams(&fake).is_empty());
}

#[test]
fn a_text_that_is_too_long_is_not_sent() {
    let a = hub();
    let fake = fake_remote(&a.c, Arc::new(|_, _| Answer::json(200, "{}")));
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    let long = "a".repeat(64 * 1024 + 1);
    let too_long = refused("BAD_REQUEST", "A text can be at most 64 KB.");
    let sent = act(&a, async |acting| {
        acting.mail(&s1(), mail("m", &long)).await
    });
    assert_eq!(sent, Err(too_long.clone()));
    let worker = new_worker(&a, &long);
    let created = act(&a, async |acting| acting.create("b", worker).await);
    assert_eq!(created, Err(too_long));
    assert!(for_teams(&fake).is_empty());
}

#[test]
fn what_the_machine_answers_is_told() {
    let a = hub();
    let fake = fake_remote(
        &a.c,
        Arc::new(|_, before| match before {
            0 => Answer::json(
                409,
                r#"{"error":{"code":"SESSION_ENDED","message":"It has ended."}}"#,
            ),
            1 => Answer::json(500, "not ours"),
            _ => Answer::cut_off(),
        }),
    );
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    let told = || act(&a, async |acting| acting.stop(&s1()).await);
    assert_eq!(told(), Err(refused("SESSION_ENDED", "It has ended.")));
    let odd = "The session's machine answered 500 Internal Server Error.";
    assert_eq!(told(), Err(refused("UNEXPECTED_ANSWER", odd)));
    assert_eq!(told(), Err(ActError::Unknown));
}

const RESUME: &str = "/api/sessions/S1/resume";
const STOP: &str = "/api/sessions/S1/team/stop";

#[test]
fn the_launch_of_an_answer_that_came_too_late_is_kept() {
    let a = hub_with(|c| {
        c.team_waits = Some(Waits {
            to_start: Duration::from_secs(1),
            ..Waits::default()
        });
    });
    let fake = fake_remote_holding(
        &a.c,
        |seen| seen.path == RESUME,
        Arc::new(|seen, _| {
            let mut answer = Answer::json(200, r#"{"id":"S1"}"#);
            if seen.path == RESUME {
                answer.headers.push((LAUNCH, "S1:late".to_string()));
            }
            answer
        }),
    );
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    let resumed = act(&a, async |acting| acting.resume(&s1()).await);
    assert_eq!(resumed, Err(ActError::Unknown));
    fake.let_one_go();
    wait_until("the launch", || {
        act(&a, async |acting| acting.stop(&s1()).await).unwrap();
        let last = fake.seen_at(STOP).pop().unwrap();
        last.header(LAUNCH) == Some("late")
    });
}

fn losing_the_first_answer(b: &Hub, lost: &'static str) -> common::remote::Respond {
    let (port, token) = (b.c.port, b.c.bearer());
    Arc::new(move |seen, before| {
        let query = seen.query.as_ref().map(|q| format!("?{q}"));
        let path = format!("{}{}", seen.path, query.unwrap_or_default());
        let mut headers = vec![("Authorization", token.as_str()), common::JSON];
        headers.extend(seen.header(LAUNCH).map(|launch| (LAUNCH, launch)));
        let body = (!seen.body.is_empty()).then_some(seen.body.as_str());
        let r = common::req(port, &seen.method, &path, &headers, body);
        if seen.path.ends_with(lost) && before == 0 {
            return Answer::cut_off();
        }
        let mut answer = Answer::json(r.status, &r.body);
        let launch = r.header(LAUNCH).map(str::to_string);
        answer.headers.extend(launch.map(|launch| (LAUNCH, launch)));
        answer
    })
}

#[test]
fn a_worker_asked_for_twice_is_opened_once() {
    let (a, b) = (hub(), hub());
    let fake = fake_remote(&a.c, losing_the_first_answer(&b, "/team-sessions"));
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    let worker = new_worker(&b, "hi");
    let ask = || {
        let worker = worker.clone();
        act(&a, async |acting| acting.create("b", worker).await)
    };
    assert_eq!(ask(), Err(ActError::Unknown));
    let started = ask().unwrap();
    assert_eq!(b.starts(), 1);
    assert_eq!(list(&b.c).len(), 1);
    assert_eq!(started.id, id(&list(&b.c)[0]));
    let at = Place::new("b", &started.id);
    act(&a, async |acting| acting.stop(&at).await).unwrap();
}

#[test]
fn a_mail_handed_in_twice_is_given_once() {
    let (a, b) = (hub(), hub());
    let fake = fake_remote(&a.c, losing_the_first_answer(&b, "/team/mail"));
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    let worker = new_worker(&b, "hi");
    let worker = act(&a, async |acting| acting.create("b", worker).await).unwrap();
    let at = Place::new("b", &worker.id);
    let send = || {
        act(&a, async |acting| {
            acting.mail(&at, mail("m1", "once")).await
        })
    };
    assert_eq!(send(), Err(ActError::Unknown));
    let status = send().unwrap();
    assert_eq!(status.id, "m1");
    assert!(!matches!(status.state, MailState::Dropped), "{status:?}");
    let given = b.given(&list(&b.c)[0]);
    let times = given.iter().filter(|(_, text)| text.ends_with("once"));
    assert_eq!(times.count(), 1, "{given:?}");
}

fn start_on(hub: &Hub, m: &str, there: &Hub, text: &str) -> Value {
    let body = create_body(&there.agent, &work_text(&there.c), text);
    let r = hub.page("POST", &format!("/api/machines/{m}/api/sessions"), &body);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn listed_by(hub: &Hub, by: &Value) -> Vec<(String, String)> {
    let text = hub.tool(by, "list_sessions", json!({})).unwrap();
    let list: Value = serde_json::from_str(&text).unwrap();
    let text = |s: &Value, key: &str| s[key].as_str().unwrap().to_string();
    let sessions = list["sessions"].as_array().unwrap().iter();
    let mut seen: Vec<_> = sessions
        .map(|s| (text(s, "title"), text(s, "state")))
        .collect();
    seen.sort();
    seen
}

fn titles_by(hub: &Hub, by: &Value) -> Vec<String> {
    let listed = listed_by(hub, by).into_iter();
    listed.map(|(title, _)| title).collect()
}

fn as_member(hub: &Hub, session: &Value) -> Member {
    Member {
        session: id(session).to_string(),
        hub: hub_id(&hub.c),
        title: session["title"].as_str().unwrap().to_string(),
        machine: "TEST-PC".to_string(),
    }
}

fn worker_of(hub: &Hub, lead: &Value, machine: &str, there: &Hub, title: &str) -> Value {
    let mut worker = new_worker(there, "work");
    worker.title = Some(title.to_string());
    worker.lead.member = as_member(hub, lead);
    let started = act(hub, async |acting| acting.create(machine, worker).await).unwrap();
    there.listed(&json!({ "id": started.id }))
}

fn run_team(hub: &Hub, lead: &Value) {
    let team = Team {
        hub: hub_id(&hub.c),
        held: false,
        elsewhere: Vec::new(),
    };
    let at = Place::new("local", id(lead));
    act(hub, async |acting| {
        acting.set_team(&at, Some(team), None).await
    })
    .unwrap();
}

fn names_of(hub: &Hub, lead: &Value) -> Vec<Value> {
    let team = hub.listed(lead)["team"].take();
    let named = team["elsewhere"].as_array().cloned().unwrap_or_default();
    named
        .into_iter()
        .map(|mut worker| worker["session"].take())
        .collect()
}

#[test]
fn each_session_lists_only_who_it_can_see() {
    let (a, b) = (hub(), hub());
    connect_hub(&a.c, "b", &b.c);
    let (ming, other) = (a.start("ming"), a.start("other"));
    let x = start_on(&a, "b", &b, "x");
    let near = worker_of(&a, &ming, "local", &a, "near");
    let far = worker_of(&a, &ming, "b", &b, "far");
    let others = worker_of(&a, &other, "local", &a, "of other");
    run_team(&a, &ming);
    wait_until("the name of the far worker", || {
        names_of(&a, &ming) == [far["id"].clone()]
    });

    let leads = ["ming", "other", "x"];
    let with = |more: &[&'static str]| -> Vec<&'static str> {
        let mut titles = [&leads[..], more].concat();
        titles.sort_unstable();
        titles
    };
    wait_until("x", || titles_by(&a, &ming) == with(&["far", "near"]));
    assert_eq!(titles_by(&a, &other), with(&["of other"]));
    assert_eq!(titles_by(&b, &x), with(&[]));
    let team = ["far", "ming", "near"];
    assert_eq!(titles_by(&a, &near), team);
    assert_eq!(titles_by(&b, &far), team);
    assert_eq!(titles_by(&a, &others), ["of other", "other"]);

    let no_such = "Not delivered: no such session in list_sessions.";
    let given = |hub: &Hub, to: &Value| hub.given(to).len();
    for (hub, from, there, to) in [
        (&a, &ming, &a, &others),
        (&a, &near, &a, &other),
        (&b, &far, &b, &x),
    ] {
        let before = given(there, to);
        assert_eq!(hub.send(from, to, "hi").unwrap_err(), no_such);
        assert_eq!(given(there, to), before);
    }
    let delivered = "Delivered. list_sessions shows \"unread\" until it has read it.";
    assert_eq!(a.send(&near, &far, "hi").unwrap(), delivered);
    assert_eq!(b.send(&far, &ming, "hi").unwrap(), delivered);
}

#[test]
fn a_renamed_agent_is_listed_by_its_new_name() {
    let (a, b) = (hub(), hub());
    connect_hub(&a.c, "b", &b.c);
    let ming = a.start("ming");
    let x = start_on(&a, "b", &b, "x");
    let agent_of = |session: &Value| {
        let text = a.tool(&ming, "list_sessions", json!({})).unwrap();
        let list: Value = serde_json::from_str(&text).unwrap();
        let mut sessions = list["sessions"].as_array().unwrap().iter();
        let found = sessions.find(|s| s["id"] == session["id"]);
        found.map(|s| s["agent"].clone())
    };
    let rename = |hub: &Hub| {
        let path = format!("/api/agents/{}", hub.agent);
        let r = hub.page("PATCH", &path, r#"{"name":"Office"}"#);
        assert_eq!(r.status, 200, "{}", r.body);
    };
    assert_eq!(agent_of(&ming), Some(json!("Work")));
    rename(&a);
    assert_eq!(agent_of(&ming), Some(json!("Office")));
    wait_until("x", || agent_of(&x) == Some(json!("Work")));
    rename(&b);
    wait_until("the new name", || agent_of(&x) == Some(json!("Office")));
}

fn kept_list(hub: &Hub) -> String {
    let db = hub.c.db();
    let read = |r: &rusqlite::Row| r.get::<_, Option<String>>(0);
    let list = db.query_row("SELECT sessions_cache FROM machines", [], read);
    list.unwrap().unwrap_or_default()
}

#[test]
fn a_machine_away_at_the_start() {
    let no_ssh = || ("no-ssh".into(), "no-ssh-keygen".into());
    let (mut a, b) = (hub_with(|c| c.ssh_programs = Some(no_ssh())), hub());
    connect_hub(&a.c, "b", &b.c);
    let ming = a.start("ming");
    let x = start_on(&a, "b", &b, "x");
    let far = worker_of(&a, &ming, "b", &b, "far");
    run_team(&a, &ming);
    wait_until("the name of the far worker", || {
        names_of(&a, &ming) == [far["id"].clone()]
    });
    wait_until("the kept list", || {
        let list = kept_list(&a);
        list.contains(id(&x)) && list.contains(id(&far))
    });

    a.c.restart();
    a.cookie = common::sign_in(&a.c);
    let again = a.start("again");
    let state = |state: &str| {
        [("again", "running"), ("ming", "ended"), ("x", state)]
            .map(|(title, state)| (title.to_string(), state.to_string()))
    };
    assert_eq!(listed_by(&a, &again), state("offline"));
    let offline = "Not delivered: the session's machine is offline.";
    assert_eq!(a.send(&again, &x, "hi").unwrap_err(), offline);
    assert_eq!(names_of(&a, &ming), [far["id"].clone()]);
    let teams = a.c.teams();
    let kept = teams.live().get(&Place::new("b", id(&far))).unwrap();
    assert!(!kept.is_online);
    assert_eq!(kept.session.lead.unwrap().session, id(&ming));

    b.end(&x);
    connect_hub(&a.c, "b", &b.c);
    wait_until("the list of now", || {
        listed_by(&a, &again) == state("ended")
    });
}

fn slow_machine(waits: Waits) -> (Hub, FakeRemote) {
    let a = hub_with(|c| c.team_waits = Some(waits));
    let fake = fake_remote_holding(
        &a.c,
        |seen| !NOT_FOR_TEAMS.contains(&seen.path.as_str()),
        Arc::new(|_, _| Answer::json(200, r#"{"id":"S1","state":"waiting"}"#)),
    );
    connect_fake(&a, &fake, hub_core::hub::FEATURES);
    (a, fake)
}

type Start<'a> = &'a dyn Fn() -> Result<(), ActError>;

#[test]
fn what_starts_an_agent_is_waited_for_longer() {
    let (a, fake) = slow_machine(Waits {
        to_start: Duration::from_secs(60),
        others: Duration::from_millis(300),
    });
    let starting_mail = || TeamMail {
        start: true,
        ..mail("m1", "hi")
    };
    let starts: [(&str, Start); 3] = [
        ("/api/team-sessions", &|| {
            let worker = new_worker(&a, "hi");
            act(&a, async |acting| acting.create("b", worker).await).map(|_| ())
        }),
        (RESUME, &|| {
            act(&a, async |acting| acting.resume(&s1()).await).map(|_| ())
        }),
        ("/api/sessions/S1/team/mail", &|| {
            act(&a, async |acting| acting.mail(&s1(), starting_mail()).await).map(|_| ())
        }),
    ];
    for (path, start) in starts {
        let teams = a.c.teams();
        let other_ended = async {
            while fake.seen_at(path).is_empty() {
                tokio::task::yield_now().await;
            }
            let stopped = teams.acting().stop(&s1()).await;
            fake.let_one_go();
            stopped
        };
        std::thread::scope(|scope| {
            let stopping = scope.spawn(|| a.c.rt.block_on(other_ended));
            assert_eq!(start(), Ok(()), "{path}");
            assert_eq!(stopping.join().unwrap(), Err(ActError::Unknown), "{path}");
        });
        fake.let_one_go();
    }
}

#[test]
fn what_starts_nothing_is_not_waited_for_long() {
    let (a, _fake) = slow_machine(Waits {
        to_start: Duration::from_secs(60 * 60),
        others: Duration::from_millis(300),
    });
    let ended = act(&a, async |acting| {
        let at = s1();
        let lead = HandedBy::Lead;
        [
            acting.mail(&at, mail("m1", "hi")).await.map(|_| ()),
            acting.take_over(&at).await.map(|_| ()),
            acting.set_lead(&at, None).await.map(|_| ()),
            acting.set_team(&at, None, None).await.map(|_| ()),
            acting.report(&at).await.map(|_| ()),
            acting.read(&at, 1).await,
            acting.stop(&at).await,
            acting.end(&at).await,
            acting.ask_user(&at, "g1-q1", lead, None).await,
            acting.answer(&at, "g1-q1", LeadAnswer::Allow).await,
            acting.remove(&at).await,
            acting.remove_agent("b", "A1").await,
        ]
    });
    for (n, ended) in ended.into_iter().enumerate() {
        assert_eq!(ended, Err(ActError::Unknown), "action {n}");
    }
}
