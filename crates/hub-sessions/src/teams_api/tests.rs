use hub_base::testing::assert_error;
use serde_json::{Value, json};

use crate::sessions::live_tests::{on_prompt, request};
use crate::sessions::tests::app::{App, By, TOKEN_ALONE, launch_of};
use crate::sessions::tests::team::{Rig, answers_at_once, member, new_script, peer, plain_mail};
use crate::sessions::{Caller, Launch};

fn team_path(id: &str, what: &str) -> String {
    format!("/api/sessions/{id}/team/{what}")
}

#[tokio::test(start_paused = true)]
async fn a_session_started_for_a_mail_gives_its_launch() {
    let rig = Rig::new();
    let app = rig.app().await;
    let id = rig.quiet().await;
    rig.write_resumable(&id, answers_at_once()).await;
    rig.end(&id).await;
    let mail = plain_mail("01W1", "Wake up");
    let body = json!({"id": "m1", "mail": mail, "wake": true, "start": true});
    let path = team_path(&id, "mail");
    let r = app.ask(TOKEN_ALONE, "POST", &path, Some(&body)).await;
    assert_eq!((r.status, &r.json()["id"]), (200, &json!("m1")));
    let (of, launch) = launch_of(&r).unwrap();
    assert_eq!(of, id);
    assert_ne!(launch, "");
    assert_eq!(rig.listed(&id).await["state"], "running");
}

#[tokio::test(start_paused = true)]
async fn a_report_is_read_by_its_number() {
    let rig = Rig::new();
    let app = rig.app().await;
    let id = rig.worker().await;
    rig.end(&id).await;
    let path = team_path(&id, "read");
    for bad in [json!(-1), json!("2"), Value::Null] {
        let body = json!({ "no": bad });
        let r = app.ask(TOKEN_ALONE, "POST", &path, Some(&body)).await;
        assert_error(&r, 400, "BAD_REQUEST", "\"no\" must be a number.");
    }
    assert_eq!(rig.listed(&id).await["report"]["read"], 0);
    let body = json!({"no": 1});
    let r = app.ask(TOKEN_ALONE, "POST", &path, Some(&body)).await;
    assert_eq!((r.status, r.json()), (200, json!({})));
    assert_eq!(rig.listed(&id).await["report"]["read"], 1);
}

fn lead_path(id: &str) -> String {
    team_path(id, "lead")
}

fn workers_team_path(id: &str) -> String {
    format!("/api/sessions/{id}/team")
}

fn new_worker(rig: &Rig) -> Value {
    let mut lead = member("01LEADA", "Ship v1");
    lead["agent"] = json!("Boss");
    json!({
        "id": ulid::Ulid::new().to_string(),
        "agentId": rig.fx.ok.id,
        "cwd": rig.fx.work_str(),
        "lead": lead,
        "task": {"from": peer("01OTHER", "Plan"), "text": "Fix the failing tests"},
    })
}

#[tokio::test(start_paused = true)]
async fn only_with_the_token() {
    let rig = Rig::new();
    let app = rig.app().await;
    let cookie = rig.sign_in(&app).await;
    let id = rig.create("hi").await;
    let team = json!({"hub": "01HUBA", "held": false, "elsewhere": []});
    for (method, path, body) in [
        (
            "PUT",
            lead_path(&id),
            json!({"lead": member("01LEADA", "x")}),
        ),
        (
            "PUT",
            workers_team_path(&id),
            json!({"team": team, "was": null}),
        ),
        ("POST", super::WORKERS_PATH.to_string(), new_worker(&rig)),
    ] {
        let r = app.ask(By::Page(&cookie), method, &path, Some(&body)).await;
        let message = "This action is only available from the command line.";
        assert_error(&r, 403, "TOKEN_REQUIRED", message);
        let r = app.ask(By::Nobody, method, &path, Some(&body)).await;
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    }
    let sessions = rig.list().await;
    assert_eq!(sessions.len(), 1);
    for key in ["lead", "team"] {
        assert_eq!(sessions[0][key], Value::Null, "{key}");
    }
}

async fn started_by_another_hub(rig: &Rig) -> (String, Launch) {
    let (agent, work) = (&rig.fx.ok.id, rig.fx.work_str());
    let caller = Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let started = rig.sessions.create_as(agent, &work, "", caller).await;
    let (view, launch) = started.unwrap();
    (view.id, launch.unwrap())
}

#[tokio::test(start_paused = true)]
async fn a_running_one_needs_its_launch() {
    let rig = Rig::new();
    let app = rig.app().await;
    let (id, launch) = started_by_another_hub(&rig).await;
    let lead = member("01LEADA", "Ship v1");
    let body = json!({ "lead": lead });
    let path = lead_path(&id);
    let put = async |launch| app.ask(By::Token(launch), "PUT", &path, Some(&body)).await;
    for wrong in [None, Some("wrong")] {
        let message = "This session was started by another Hub.";
        assert_error(&put(wrong).await, 409, "STARTED_ELSEWHERE", message);
    }
    assert_eq!(rig.listed(&id).await["lead"], Value::Null);
    let r = put(Some(launch.as_str())).await;
    assert_eq!((r.status, &r.json()["lead"]), (200, &lead));
    rig.put_lead(&id, &Value::Null).await.unwrap();

    rig.end(&id).await;
    let r = put(None).await;
    assert_eq!((r.status, &r.json()["lead"]), (200, &lead));
    let path = lead_path("01JF9Q0000000000000000000");
    let r = app.ask(TOKEN_ALONE, "PUT", &path, Some(&body)).await;
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
}

#[tokio::test(start_paused = true)]
async fn what_a_lead_and_a_team_look_like() {
    let rig = Rig::new();
    let app = rig.app().await;
    let id = rig.quiet().await;
    let mut long = member("01LEADA", "x");
    long["title"] = json!("a".repeat(64 * 1024 + 1));
    let shape = "\"lead\" must have the strings \"session\", \"hub\", \"title\" and \"machine\", or be null.";
    for (body, message) in [
        (json!({}), shape),
        (json!({"lead": {"session": "01LEADA"}}), shape),
        (json!({ "lead": long }), "A text can be at most 64 KB."),
    ] {
        let path = lead_path(&id);
        let r = app.ask(TOKEN_ALONE, "PUT", &path, Some(&body)).await;
        assert_error(&r, 400, "BAD_REQUEST", message);
    }
    for body in [json!({"team": null}), json!({"team": {}, "was": null})] {
        let path = workers_team_path(&id);
        let r = app.ask(TOKEN_ALONE, "PUT", &path, Some(&body)).await;
        assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
    }
    let now = rig.listed(&id).await;
    assert_eq!((&now["lead"], &now["team"]), (&Value::Null, &Value::Null));
}

#[tokio::test(start_paused = true)]
async fn what_a_new_worker_looks_like() {
    let rig = Rig::new();
    let app = rig.app().await;
    let ask = async |body: &Value| {
        app.ask(TOKEN_ALONE, "POST", super::WORKERS_PATH, Some(body))
            .await
    };
    let mut no_lead_agent = new_worker(&rig);
    no_lead_agent["lead"]
        .as_object_mut()
        .unwrap()
        .remove("agent");
    let mut no_ulid = new_worker(&rig);
    no_ulid["id"] = json!("x");
    for body in [no_lead_agent, no_ulid] {
        let r = ask(&body).await;
        assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
    }
    for (title, message) in [
        (" \n", "The name can't be empty."),
        (&"a".repeat(201), "The name can be at most 200 characters."),
    ] {
        let mut body = new_worker(&rig);
        body["title"] = json!(title);
        assert_error(&ask(&body).await, 400, "BAD_REQUEST", message);
    }
    assert!(rig.list().await.is_empty());
    assert!(rig.calls().is_empty());

    let mut body = new_worker(&rig);
    body["title"] = json!(" My\ntitle ");
    let r = ask(&body).await;
    assert_eq!((r.status, &r.json()["title"]), (201, &json!("My title")));
    let (of, _) = launch_of(&r).unwrap();
    assert_eq!(r.json()["id"], of);
}

#[tokio::test(start_paused = true)]
async fn what_an_answer_of_the_lead_looks_like() {
    let rig = Rig::new();
    let app = rig.app().await;
    rig.write_script(new_script(on_prompt(json!([request("q1")]))));
    let (id, launch) = started_by_another_hub(&rig).await;
    let lead = member("01LEADA", "Ship v1");
    rig.put_lead(&id, &lead).await.unwrap();
    rig.ask(&id, "g1-q1").await;
    let owner = By::Token(Some(launch.as_str()));
    let before = rig.calls().len();
    let one_of = "Send one of \"allow\": true, \"answers\" and \"refuse\".";
    let from = "\"from\" must have the strings \"session\", \"title\", \"agent\" and \"machine\".";
    for (what, body, message) in [
        ("answer", json!({}), one_of),
        ("answer", json!({"allow": false}), one_of),
        ("answer", json!({"allow": true, "refuse": ""}), one_of),
        ("answer", json!({"refuse": "Use a copy"}), from),
        (
            "ask-user",
            json!({"by": "me"}),
            "\"by\" must be \"lead\" or \"hub\".",
        ),
    ] {
        let mut body = body;
        body["requestId"] = json!("g1-q1");
        let path = team_path(&id, what);
        let r = app.ask(owner, "POST", &path, Some(&body)).await;
        assert_error(&r, 400, "BAD_REQUEST", message);
    }
    assert_eq!(rig.requests(&id).await, ["g1-q1"]);
    assert_eq!(rig.calls().len(), before);

    let refusal = json!({"requestId": "g1-q1", "refuse": " "});
    let path = team_path(&id, "answer");
    let r = app.ask(owner, "POST", &path, Some(&refusal)).await;
    assert_eq!((r.status, r.json()), (200, json!({})));
    assert_eq!(rig.calls_named("refuse")[0]["words"], "");
}

#[tokio::test(start_paused = true)]
async fn a_team_needs_no_launch() {
    let rig = Rig::new();
    let app = rig.app().await;
    let (id, _) = started_by_another_hub(&rig).await;
    let team = json!({"hub": "01HUBA", "held": false, "elsewhere": [member("01W1", "One")]});
    let body = json!({"team": team, "was": null});
    let path = workers_team_path(&id);
    let r = app.ask(TOKEN_ALONE, "PUT", &path, Some(&body)).await;
    assert_eq!((r.status, &r.json()["team"]), (200, &team));
    let r = app.ask(TOKEN_ALONE, "PUT", &path, Some(&body)).await;
    assert_eq!((r.status, r.code().as_str()), (409, "TEAM_TAKEN"));
}

struct Led {
    rig: Rig,
    app: App,
    id: String,
    launch: Launch,
}

impl Led {
    async fn asking(asked: Value) -> Led {
        let rig = Rig::new();
        let app = rig.app().await;
        let mut rules = on_prompt(json!([asked]));
        rules["addPrompts"] = json!([{"read": "never"}]);
        rig.write_script(new_script(rules));
        let (id, launch) = started_by_another_hub(&rig).await;
        let lead = member("01LEADA", "Ship v1");
        rig.put_lead(&id, &lead).await.unwrap();
        rig.ask(&id, "g1-q1").await;
        Led {
            rig,
            app,
            id,
            launch,
        }
    }

    async fn post(&self, what: &str, status: u16, body: &Value) {
        let by = By::Token(Some(self.launch.as_str()));
        let path = team_path(&self.id, what);
        let r = self.app.ask(by, "POST", &path, Some(body)).await;
        assert_eq!((r.status, r.json()), (status, json!({})));
    }
}

fn permission() -> Value {
    let mut asked = request("q1");
    asked["data"]["options"] = json!([
        {"id": "always", "label": "Always", "role": "always"},
        {"id": "once", "label": "Allow once", "role": "once"},
    ]);
    asked
}

fn question() -> Value {
    let mut asked = request("q1");
    let options = json!([{"id": "0", "label": "Red"}, {"id": "1", "label": "Blue"}]);
    asked["data"]["kind"] = json!("question");
    asked["data"]["options"] = json!([]);
    asked["data"]["questions"] =
        json!([{"id": "0", "text": "Which?", "options": options, "multi": false, "own": true}]);
    asked
}

#[tokio::test(start_paused = true)]
async fn what_the_lead_says_reaches_the_agent() {
    for (asked, given, answer) in [
        (
            permission(),
            json!({"allow": true}),
            json!({"optionId": "once"}),
        ),
        (
            question(),
            json!({"answers": {"0": ["1"]}}),
            json!({"answers": {"0": ["1"]}}),
        ),
    ] {
        let led = Led::asking(asked).await;
        let mut body = given;
        body["requestId"] = json!("g1-q1");
        led.post("answer", 200, &body).await;
        let answers = led.rig.calls_named("answer");
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["answer"], answer);
    }

    let led = Led::asking(permission()).await;
    let from = peer("01LEADA", "Ship v1");
    let refusal = json!({"requestId": "g1-q1", "refuse": "Use a copy", "from": from});
    led.post("answer", 200, &refusal).await;
    let letter = led.rig.calls_named("add_prompt")[0]["text"].take();
    let letter = letter.as_str().unwrap();
    assert!(
        letter.contains("from your lead, which decides for the user"),
        "{letter}"
    );
    assert!(letter.ends_with("\n\nUse a copy"), "{letter}");
    assert_eq!(led.rig.calls_named("refuse")[0]["words"], "Use a copy");
}

#[tokio::test(start_paused = true)]
async fn a_request_is_handed_over_as_asked() {
    let led = Led::asking(permission()).await;
    let body = json!({"requestId": "g1-q1", "by": "lead", "note": "Is that OK?"});
    led.post("ask-user", 200, &body).await;
    let ask = led.rig.asks(&led.id).await[0].take();
    assert_eq!(
        (&ask["to"], &ask["by"], &ask["note"]),
        (&json!("user"), &json!("lead"), &json!("Is that OK?"))
    );
}

#[tokio::test(start_paused = true)]
async fn what_the_lead_ends_or_stops_is_read_already() {
    for (what, state) in [("stop", "stopped"), ("end", "ended")] {
        let led = Led::asking(permission()).await;
        led.post(what, 202, &json!({})).await;
        led.rig.wait_report(&led.id, 1).await;
        let by = By::Token(Some(led.launch.as_str()));
        let path = team_path(&led.id, "report");
        let r = led.app.ask(by, "GET", &path, None).await;
        let report = r.json();
        assert_eq!(
            (&report["no"], &report["read"], &report["state"]),
            (&json!(1), &json!(1), &json!(state))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_mail_that_is_not_to_wake_is_kept() {
    let rig = Rig::new();
    let app = rig.app().await;
    let (id, launch) = started_by_another_hub(&rig).await;
    let mail = plain_mail("01W1", "For later");
    let body = json!({"id": "m1", "mail": mail, "wake": false, "start": true});
    let (by, path) = (By::Token(Some(launch.as_str())), team_path(&id, "mail"));
    let r = app.ask(by, "POST", &path, Some(&body)).await;
    let kept = json!({"id": "m1", "state": "kept", "why": "later"});
    assert_eq!((r.status, r.json()), (200, kept));
}
