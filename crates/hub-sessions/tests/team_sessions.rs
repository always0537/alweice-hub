#![cfg(feature = "testing")]

mod common;

use common::live::*;
use common::{JSON, Resp, START, Socket, TestCore, browser, connect, sign_in, until};
use serde_json::{Value, json};

const LAUNCH: &str = "x-alweice-launch";
const WORKERS: &str = "/api/team-sessions";
const NOBODY: &str = "01JF9Q0000000000000000000";

fn team_core() -> (TestCore, String) {
    let c = core();
    write_script(&c, script());
    let agent = add_agent(&c, None, "Work");
    (c, agent)
}

fn script() -> Value {
    live(
        json!({"agentSessionId": null}),
        on_prompt(json!([turn_done()])),
    )
}

fn start(c: &TestCore, agent: &str) -> String {
    create(c, agent, "hi")["id"].as_str().unwrap().to_string()
}

fn team_path(id: &str) -> String {
    format!("/api/sessions/{id}/team")
}

fn lead_path(id: &str) -> String {
    format!("/api/sessions/{id}/team/lead")
}

fn put_with_launch(c: &TestCore, path: &str, launch: Option<&str>, body: &Value) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str()), JSON];
    headers.extend(launch.map(|launch| (LAUNCH, launch)));
    c.req("PUT", path, &headers, Some(&body.to_string()))
}

fn put_lead(c: &TestCore, of: &str, lead: &Value) -> Resp {
    let body = json!({ "lead": lead }).to_string();
    send(c, "PUT", &lead_path(of), Some(&body))
}

fn put_team_without_launch(c: &TestCore, id: &str, team: &Value, was: Option<&str>) -> Resp {
    put_with_launch(
        c,
        &team_path(id),
        None,
        &json!({ "team": team, "was": was }),
    )
}

fn ok(r: &Resp) -> Value {
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn member(session: &str, title: &str) -> Value {
    json!({"session": session, "hub": "01HUBA", "title": title, "machine": "OFFICE-PC"})
}

fn team(hub: &str, elsewhere: &[Value]) -> Value {
    json!({"hub": hub, "held": false, "elsewhere": elsewhere})
}

fn listed(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

fn patches_until_pinned(
    c: &TestCore,
    socket: &mut Socket,
    id: &str,
    key: &str,
    fence: &str,
) -> Vec<Value> {
    let path = format!("/api/sessions/{fence}/pin");
    ok(&send(c, "PUT", &path, Some(r#"{"pinned":true}"#)));
    let seen = until(socket, |e| {
        e["session"] == fence && e["data"]["pinnedAt"].is_i64()
    });
    ok(&send(c, "PUT", &path, Some(r#"{"pinned":false}"#)));
    until(socket, |e| {
        e["session"] == fence && e["type"] == "session.patch" && e["data"]["pinnedAt"].is_null()
    });
    seen.into_iter()
        .filter(|e| e["type"] == "session.patch" && e["session"] == id)
        .map(|mut e| e["data"].take())
        .filter(|data| data.get(key).is_some())
        .collect()
}

#[test]
fn a_session_alone_has_no_team() {
    let (c, agent) = team_core();
    let mut socket = connect(&c);
    let id = start(&c, &agent);
    let added = until(&mut socket, |e| e["type"] == "session.added");
    for view in [listed(&c, &id), added.last().unwrap()["data"].clone()] {
        for key in ["lead", "team", "report"] {
            assert_eq!(view.get(key), Some(&Value::Null), "{key}: {view}");
        }
    }
}

#[test]
fn a_lead_is_kept_with_the_worker() {
    let (mut c, agent) = team_core();
    let (worker, fence) = (start(&c, &agent), start(&c, &agent));
    let mut socket = connect(&c);
    let (one, two) = (member("01LEADA", "Ship v1"), member("01LEADB", "Ship v2"));
    for lead in [&one, &two, &Value::Null, &two] {
        let report = match lead {
            Value::Null => Value::Null,
            _ => json!({"no": 0, "read": 0}),
        };
        for sent in [1, 0] {
            let view = ok(&put_lead(&c, &worker, lead));
            assert_eq!((&view["lead"], &view["report"]), (lead, &report));
            assert_eq!(listed(&c, &worker)["lead"], *lead);
            let patches = patches_until_pinned(&c, &mut socket, &worker, "lead", &fence);
            assert_eq!(patches.len(), sent, "{patches:?}");
            for patch in patches {
                let expected = json!({"lead": lead, "report": report, "pinnedAt": null});
                assert_eq!(patch, expected);
            }
        }
    }
    assert_eq!(listed(&c, &worker)["state"], "running");
    let starts = call_names(&c)
        .iter()
        .filter(|call| *call == "start")
        .count();
    assert_eq!(starts, 2);

    c.restart();
    assert_eq!(listed(&c, &worker)["lead"], two);
    assert_eq!(listed(&c, &fence)["lead"], Value::Null);
}

#[test]
fn a_worker_is_not_pinned() {
    let (c, agent) = team_core();
    let (worker, fence) = (start(&c, &agent), start(&c, &agent));
    let path = format!("/api/sessions/{}/pin", worker);
    let pinned = ok(&send(&c, "PUT", &path, Some(r#"{"pinned":true}"#)));
    assert!(pinned["pinnedAt"].is_i64());
    let mut socket = connect(&c);
    let lead = member("01LEADA", "Ship v1");
    let view = ok(&put_lead(&c, &worker, &lead));
    assert_eq!((&view["lead"], &view["pinnedAt"]), (&lead, &Value::Null));
    assert_eq!(listed(&c, &worker)["pinnedAt"], Value::Null);
    let patches: Vec<Value> = patches_until_pinned(&c, &mut socket, &worker, "pinnedAt", &fence)
        .into_iter()
        .filter(|patch| patch["pinnedAt"].is_null())
        .collect();
    assert_eq!(patches.len(), 1, "{patches:?}");
    assert_eq!(patches[0]["lead"], lead);
}

#[test]
fn leads_that_are_refused() {
    let (c, agent) = team_core();
    let (worker, other) = (start(&c, &agent), start(&c, &agent));
    let elsewhere = member("01LEADA", "Ship v1");
    assert_eq!(ok(&put_lead(&c, &worker, &elsewhere))["lead"], elsewhere);
    let mut third = new_worker(&c, &agent);
    third["lead"]["session"] = json!(worker);
    let r = post_worker(&c, &third);
    assert_error(&r, 400, "BAD_LEAD", "This session can't be the lead.");
    assert_eq!(list(&c).len(), 2);
    for (of, lead) in [(&other, &other), (&other, &worker), (&worker, &worker)] {
        let r = put_lead(&c, of, &member(lead, "x"));
        assert_error(&r, 400, "BAD_LEAD", "This session can't be the lead.");
    }
    assert_eq!(listed(&c, &other)["lead"], Value::Null);
    assert_eq!(listed(&c, &worker)["lead"], elsewhere);

    let mut long = member("01LEADA", "x");
    long["title"] = json!("a".repeat(64 * 1024 + 1));
    let shape = "\"lead\" must have the strings \"session\", \"hub\", \"title\" and \"machine\", or be null.";
    for (body, message) in [
        (json!({}), shape),
        (json!({"lead": {"session": "01LEADA"}}), shape),
        (json!({ "lead": long }), "A text can be at most 64 KB."),
    ] {
        let r = send(&c, "PUT", &lead_path(&other), Some(&body.to_string()));
        assert_error(&r, 400, "BAD_REQUEST", message);
    }
}

#[test]
fn only_the_hub_that_runs_a_team_changes_it() {
    let (c, agent) = team_core();
    let (id, fence) = (start(&c, &agent), start(&c, &agent));
    let mut socket = connect(&c);
    let taken = |r: &Resp| assert_error(r, 409, "TEAM_TAKEN", "Another Hub runs this team now.");
    let shown = |expected: &Value| assert_eq!(listed(&c, &id)["team"], *expected);

    let first = team("01HUBA", &[member("01W2", "Two"), member("01W1", "One")]);
    taken(&put_team_without_launch(&c, &id, &first, Some("01HUBA")));
    shown(&Value::Null);
    assert_eq!(
        ok(&put_team_without_launch(&c, &id, &first, None))["team"],
        first
    );
    shown(&first);

    let mut second = team("01HUBB", &[member("01W3", "Three")]);
    second["held"] = json!(true);
    for was in [None, Some("01HUBB")] {
        taken(&put_team_without_launch(&c, &id, &second, was));
        taken(&put_team_without_launch(&c, &id, &Value::Null, was));
    }
    shown(&first);
    let view = ok(&put_team_without_launch(&c, &id, &second, Some("01HUBA")));
    assert_eq!(view["team"], second);
    shown(&second);

    let teams = [team("01HUBC", &[]), team("01HUBD", &[])];
    let answers: Vec<(u16, &Value)> = std::thread::scope(|scope| {
        let (c, id) = (&c, &id);
        let asked = teams.each_ref().map(|team| {
            scope.spawn(move || {
                (
                    put_team_without_launch(c, id, team, Some("01HUBB")).status,
                    team,
                )
            })
        });
        asked.map(|one| one.join().unwrap()).to_vec()
    });
    let mut statuses: Vec<u16> = answers.iter().map(|(status, _)| *status).collect();
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    let won = answers.iter().find(|(status, _)| *status == 200).unwrap().1;
    shown(won);

    let hub = won["hub"].as_str();
    assert_eq!(
        ok(&put_team_without_launch(&c, &id, &Value::Null, hub))["team"],
        Value::Null
    );
    shown(&Value::Null);
    let patches = patches_until_pinned(&c, &mut socket, &id, "team", &fence);
    let sent: Vec<Value> = patches.into_iter().map(|mut p| p["team"].take()).collect();
    assert_eq!(sent, [first, second, won.clone(), Value::Null]);

    let r = put_team_without_launch(&c, NOBODY, &Value::Null, None);
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    for body in [json!({"team": null}), json!({"team": {}, "was": null})] {
        let r = send(&c, "PUT", &team_path(&id), Some(&body.to_string()));
        assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
    }
}

#[test]
fn only_with_the_token() {
    let (c, agent) = team_core();
    let id = start(&c, &agent);
    let cookie = sign_in(&c);
    let calls = [
        (
            "PUT",
            lead_path(&id),
            json!({"lead": member("01LEADA", "x")}),
        ),
        (
            "PUT",
            team_path(&id),
            json!({"team": team("01HUBA", &[]), "was": null}),
        ),
        ("POST", WORKERS.to_string(), new_worker(&c, &agent)),
    ];
    for (method, path, body) in &calls {
        let body = body.to_string();
        let r = browser(&c, &cookie, method, path, Some(&body));
        let message = "This action is only available from the command line.";
        assert_error(&r, 403, "TOKEN_REQUIRED", message);
        let r = c.req(method, path, &[JSON], Some(&body));
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    }
    let sessions = list(&c);
    assert_eq!(sessions.len(), 1);
    for key in ["lead", "team"] {
        assert_eq!(sessions[0][key], Value::Null, "{key}");
    }
}

#[test]
fn a_running_one_needs_its_launch() {
    let (c, agent) = team_core();
    let body = create_body(&agent, &work_text(&c), "hi");
    let r = send(&c, "POST", "/api/sessions", Some(&body));
    let (id, launch) = r.header(LAUNCH).unwrap().split_once(':').unwrap();
    let lead = member("01LEADA", "Ship v1");
    let put =
        |id: &str, launch| put_with_launch(&c, &lead_path(id), launch, &json!({ "lead": lead }));
    for launch in [None, Some("wrong")] {
        let message = "This session was started by another Hub.";
        assert_error(&put(id, launch), 409, "STARTED_ELSEWHERE", message);
    }
    assert_eq!(listed(&c, id)["lead"], Value::Null);
    assert_eq!(ok(&put(id, Some(launch)))["lead"], lead);
    ok(&put_lead(&c, id, &Value::Null));

    let r = send(&c, "POST", &format!("/api/sessions/{id}/end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_until("the end", || listed(&c, id)["state"] == "ended");
    assert_eq!(ok(&put(id, None))["lead"], lead);
    let r = put(NOBODY, None);
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
}

const TASK: &str = "Fix the failing tests\nAll of them";

fn new_worker(c: &TestCore, agent: &str) -> Value {
    let mut lead = member("01LEADA", "Ship v1");
    lead["agent"] = json!("Boss");
    json!({
        "id": ulid::Ulid::new().to_string(),
        "agentId": agent,
        "cwd": work_text(c),
        "lead": lead,
        "task": {
            "from": {"session": "01OTHER", "title": "Plan", "agent": "Helper", "machine": "dev-box"},
            "text": TASK,
        },
    })
}

fn post_worker(c: &TestCore, body: &Value) -> Resp {
    send(c, "POST", WORKERS, Some(&body.to_string()))
}

fn calls_named(c: &TestCore, name: &str) -> Vec<Value> {
    let mut calls = calls(c);
    calls.retain(|call| call["call"] == name);
    calls
}

#[test]
fn a_worker_starts_with_its_task() {
    let (c, agent) = team_core();
    let mut socket = connect(&c);
    let r = post_worker(&c, &new_worker(&c, &agent));
    assert_eq!(r.status, 201, "{}", r.body);
    let view = r.json();
    let id = view["id"].as_str().unwrap();
    let lead = member("01LEADA", "Ship v1");
    let added = until(&mut socket, |e| e["type"] == "session.added");
    for shown in [&view, &added.last().unwrap()["data"], &listed(&c, id)] {
        assert_eq!(shown["lead"], lead);
        assert_eq!(shown["title"], "Fix the failing tests");
    }

    let given = calls_named(&c, "prompt")[0]["text"].take();
    let lines: Vec<&str> = given.as_str().unwrap().lines().collect();
    let opened_by =
        r#"Opened by: {"session":"01OTHER","title":"Plan","agent":"Helper","machine":"dev-box"}"#;
    let led_by =
        r#"Lead: {"session":"01LEADA","title":"Ship v1","agent":"Boss","machine":"OFFICE-PC"}"#;
    assert_eq!(&lines[1..3], [opened_by, led_by]);
    assert!(given.as_str().unwrap().ends_with(&format!("\n\n{TASK}")));

    let (of, launch) = r.header(LAUNCH).unwrap().split_once(':').unwrap();
    assert_eq!(of, id);
    let no_lead = json!({"lead": null});
    ok(&put_with_launch(&c, &lead_path(id), Some(launch), &no_lead));
}

#[test]
fn a_worker_gets_its_title_and_model() {
    let (c, agent) = team_core();
    let named = ev("title", json!({"title": "The agent's own"}));
    let steps = on_prompt(json!([named, turn_done()]));
    let models = json!([{"id": "default", "name": "Default"}, {"id": "m-2", "name": "Fast"}]);
    let start = json!({"agentSessionId": null, "models": models});
    write_script(&c, live(start, steps));
    for (id_or_name, title) in [("FAST", " My\ntitle "), ("M-2", "My title")] {
        let before = call_names(&c).len();
        let mut body = new_worker(&c, &agent);
        body["title"] = json!(title);
        body["model"] = json!(id_or_name);
        let r = post_worker(&c, &body);
        assert_eq!(r.status, 201, "{}", r.body);
        let id = r.json()["id"].as_str().unwrap().to_string();
        wait_until("the turn to end", || listed(&c, &id)["attention"] == "done");
        assert_eq!(listed(&c, &id)["title"], "My title");
        let calls = calls(&c).split_off(before);
        let names: Vec<_> = calls.iter().map(|call| &call["call"]).collect();
        assert_eq!(names, ["start", "set_model", "prompt"]);
        assert_eq!(calls[1]["model"], "m-2");
    }
    let too_long = "a".repeat(201);
    for (title, message) in [
        (" \n", "The name can't be empty."),
        (&too_long, "The name can be at most 200 characters."),
    ] {
        let mut body = new_worker(&c, &agent);
        body["title"] = json!(title);
        assert_error(&post_worker(&c, &body), 400, "BAD_REQUEST", message);
    }
    assert_eq!(list(&c).len(), 2);
}

fn assert_nothing_left(c: &TestCore, body: &Value, status: u16, code: &str) -> Resp {
    let ids = |c| -> Vec<Value> { list(c).into_iter().map(|mut s| s["id"].take()).collect() };
    let agents_running = |c| {
        let ended = calls_named(c, "close").len() + calls_named(c, "kill").len();
        calls_named(c, "start").len() - ended
    };
    let (sessions, running) = (ids(c), agents_running(c));
    let r = post_worker(c, body);
    assert_eq!((r.status, r.code().as_str()), (status, code), "{}", r.body);
    assert_eq!(ids(c), sessions, "{code}");
    assert_eq!(agents_running(c), running, "{code}");
    r
}

#[test]
fn one_that_fails_leaves_nothing() {
    let (c, agent) = team_core();
    let with = |key: &str, value: Value| {
        let mut body = new_worker(&c, &agent);
        body[key] = value;
        body
    };
    let missing = work(&c).join("missing").display().to_string();
    assert_nothing_left(&c, &with("cwd", json!(missing)), 400, "CWD_NOT_FOUND");
    assert_nothing_left(&c, &with("agentId", json!("x")), 404, "AGENT_NOT_FOUND");
    let mut blank = new_worker(&c, &agent);
    blank["task"]["text"] = json!(" \n");
    assert_nothing_left(&c, &blank, 400, "EMPTY_PROMPT");
    let mut no_lead_agent = new_worker(&c, &agent);
    no_lead_agent["lead"]
        .as_object_mut()
        .unwrap()
        .remove("agent");
    assert_nothing_left(&c, &no_lead_agent, 400, "BAD_REQUEST");
    assert_nothing_left(&c, &with("id", json!("x")), 400, "BAD_REQUEST");
    assert!(calls(&c).is_empty());

    let unknown = with("model", json!("x"));
    let r = assert_nothing_left(&c, &unknown, 400, "UNKNOWN_MODEL");
    let message = r#"Unknown model "x". This agent has: Default, Fast."#;
    assert_eq!(r.json()["error"]["message"], message);

    let refuse = json!({"prompts": [{"error": {"kind": "rejected", "message": "no"}}]});
    write_script(&c, live(json!({"agentSessionId": null}), refuse));
    assert_nothing_left(&c, &new_worker(&c, &agent), 424, "AGENT_REJECTED");
    assert_eq!(calls_named(&c, "start").len(), 2);

    let broken = json!({"agentSessionId": null, "error": {"kind": "spawn", "message": "x"}});
    write_script(&c, live(broken, json!({})));
    let before = list(&c);
    let r = post_worker(&c, &new_worker(&c, &agent));
    assert_eq!((r.status, r.code().as_str()), (424, "AGENT_START_FAILED"));
    assert_eq!(list(&c), before);
}

#[test]
fn an_agent_held_back_by_its_quota_gets_no_worker() {
    let (c, agent) = team_core();
    let nearly_full = ev(
        "quota",
        json!({
            "windows": [{"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": START + 3600}],
            "extra": {"available": true, "spendingUntil": null},
        }),
    );
    let fill = on_prompt(json!([nearly_full]));
    write_script(&c, live(json!({"agentSessionId": null}), fill));
    let filling = start(&c, &agent);
    wait_until("the pause", || listed(&c, &filling)["state"] == "ended");
    assert_nothing_left(&c, &new_worker(&c, &agent), 409, "QUOTA_PAUSED");
}

#[test]
fn the_same_id_starts_one() {
    let (c, agent) = team_core();
    let slow = json!({"agentSessionId": null, "delayMs": 300});
    write_script(&c, live(slow, on_prompt(json!([turn_done()]))));
    let body = new_worker(&c, &agent);
    let ask = || {
        let r = post_worker(&c, &body);
        assert_eq!(r.status, 201, "{}", r.body);
        r.header(LAUNCH).unwrap().to_string()
    };
    let (one, two) = std::thread::scope(|scope| {
        let (one, two) = (scope.spawn(ask), scope.spawn(ask));
        (one.join().unwrap(), two.join().unwrap())
    });
    assert_eq!(one, two);
    assert_eq!(ask(), one);
    assert_eq!(list(&c).len(), 1);
    assert_eq!(calls_named(&c, "start").len(), 1);
    assert_eq!(calls_named(&c, "prompt").len(), 1);
}

fn fill_the_team_tables(c: &TestCore, id: &str) {
    let sql = format!(
        "INSERT INTO workers (session, lead, lead_hub, lead_title, lead_machine)
         VALUES ('{id}', '01LEADA', '01HUBA', 'x', 'm');
         INSERT INTO teams (lead, hub) VALUES ('{id}', '01HUBA');
         INSERT INTO team_elsewhere (lead, worker, hub, title, machine)
         VALUES ('{id}', '01W1', '01HUBB', 'x', 'm'), ('{id}', '01W2', '01HUBB', 'x', 'm');
         INSERT INTO team_mail (id, session, sender, mail)
         VALUES ('one for {id}', '{id}', '01W1', '{{}}'), ('two for {id}', '{id}', '01W1', '{{}}');"
    );
    c.db().execute_batch(&sql).unwrap();
}

fn team_rows(c: &TestCore, id: &str) -> [i64; 4] {
    [
        "workers WHERE session",
        "teams WHERE lead",
        "team_elsewhere WHERE lead",
        "team_mail WHERE session",
    ]
    .map(|of| {
        let sql = format!("SELECT count(*) FROM {of} = ?1");
        c.db().query_row(&sql, [id], |r| r.get(0)).unwrap()
    })
}

#[test]
fn removing_takes_its_rows() {
    let (c, agent) = team_core();
    let second_home = c.home().join(".claude-2");
    std::fs::create_dir(&second_home).unwrap();
    std::fs::write(second_home.join(".credentials.json"), "").unwrap();
    let other_agent = add_agent(&c, Some(&second_home.display().to_string()), "Two");
    let [stays, deleted] = [(); 2].map(|()| start(&c, &agent));
    let of_the_agent = [(); 2].map(|()| start(&c, &other_agent));
    let empty = create(&c, &agent, "")["id"].as_str().unwrap().to_string();
    let every = [&stays, &deleted, &of_the_agent[0], &of_the_agent[1], &empty];
    for id in every {
        fill_the_team_tables(&c, id);
        assert_eq!(team_rows(&c, id), [1, 1, 2, 2]);
    }
    let gone = |id: &str| {
        assert_eq!(team_rows(&c, id), [0; 4]);
        assert_eq!(team_rows(&c, &stays), [1, 1, 2, 2]);
    };

    let r = send(&c, "DELETE", &format!("/api/sessions/{deleted}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    gone(&deleted);

    let r = send(&c, "DELETE", &format!("/api/agents/{other_agent}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    of_the_agent.iter().for_each(|id| gone(id));

    let body = json!({ "replaces": empty }).to_string();
    let resume = format!("/api/sessions/{stays}/resume");
    ok(&send(&c, "POST", &resume, Some(&body)));
    wait_until("the empty session to go", || list(&c).len() == 1);
    gone(&empty);
}
