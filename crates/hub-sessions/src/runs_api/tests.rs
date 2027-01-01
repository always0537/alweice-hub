use hub_base::lock::LOCK_AFTER_SECS;
use hub_base::testing::assert_error;
use hub_live::testing::{RUN_STATUS, RUN_TO_NEW, RUN_TO_SESSION};
use serde_json::{Value, json};

use super::{RUNS_PATH, new_run};
use crate::sessions::live_tests::on_prompt;
use crate::sessions::tests::app::{By, TOKEN_ALONE, launch_of};
use crate::sessions::tests::team::{Rig, new_script};
use crate::sessions::{RunState, RunTo, RunView};

fn read(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

fn run_to_new(rig: &Rig) -> Value {
    let mut run = read(RUN_TO_NEW);
    run["to"]["agentId"] = json!(rig.fx.ok.id);
    run["to"]["cwd"] = json!(rig.fx.work_str());
    run
}

fn path_of(run: &Value) -> String {
    format!("{RUNS_PATH}/{}", run["id"].as_str().unwrap())
}

#[test]
fn a_run_is_read_as_the_other_hub_wrote_it() {
    for json in [RUN_TO_NEW, RUN_TO_SESSION] {
        let body = read(json);
        let run = new_run(body.as_object().unwrap()).unwrap();
        let to = match run.to {
            RunTo::New {
                agent_id,
                cwd,
                model,
            } => json!({"agentId": agent_id, "cwd": cwd, "model": model}),
            RunTo::Session(session) => json!({ "session": session }),
        };
        let schedule = json!({
            "id": run.schedule.id,
            "name": run.schedule.name,
            "machine": run.schedule.machine,
        });
        let id = run.id.to_string();
        let again = json!({"id": id, "schedule": schedule, "text": run.text, "to": to});
        assert_eq!(again, body);
    }
    let status = RunView {
        id: "01KE0000000000000000000001".to_string(),
        session: "01JSESSION".to_string(),
        state: RunState::Working,
        why: None,
    };
    assert_eq!(json!(status), read(RUN_STATUS));
}

#[tokio::test(start_paused = true)]
async fn what_a_run_looks_like() {
    let rig = Rig::new();
    let app = rig.app().await;
    let with = |key: &str, value: Value| {
        let mut run = run_to_new(&rig);
        run[key] = value;
        run
    };
    let good = run_to_new(&rig);
    let mut both = good["to"].clone();
    both["session"] = json!("01JSESSION");
    let only_the_agent = json!({"agentId": rig.fx.ok.id});
    let schedule = |name: &str| json!({"id": "01J", "name": name, "machine": "main-pc"});
    for run in [
        json!({}),
        with("id", json!("x")),
        with("id", Value::Null),
        with("to", both),
        with("to", json!({})),
        with("to", only_the_agent),
        with("to", Value::Null),
        with("schedule", json!({"id": "01J", "name": "Daily work"})),
        with("schedule", schedule(" \n")),
        with("schedule", schedule(&"a".repeat(201))),
        with("text", json!("a".repeat(64 * 1024 + 1))),
        with("text", Value::Null),
    ] {
        let r = app.ask(TOKEN_ALONE, "POST", RUNS_PATH, Some(&run)).await;
        assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"), "{run}");
    }
    assert!(rig.list().await.is_empty());
    assert!(rig.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_run_is_started_read_and_forgotten() {
    let rig = Rig::new();
    let app = rig.app().await;
    rig.write_script(new_script(on_prompt(json!([]))));
    let run = run_to_new(&rig);
    let (path, token) = (path_of(&run), TOKEN_ALONE);
    let r = app.ask(token, "POST", RUNS_PATH, Some(&run)).await;
    let (of, launch) = launch_of(&r).unwrap();
    let mut working = read(RUN_STATUS);
    working["session"] = json!(of);
    assert_eq!((r.status, r.json()), (200, working.clone()));

    let again = app.ask(token, "POST", RUNS_PATH, Some(&run)).await;
    assert_eq!((again.status, again.json()), (200, working.clone()));
    assert_eq!(launch_of(&again), Some((of, launch)));
    let r = app.ask(token, "GET", &path, None).await;
    assert_eq!((r.status, r.json()), (200, working));

    let mut more = read(RUN_TO_SESSION);
    more["id"] = json!(ulid::Ulid::new().to_string());
    more["to"]["session"] = json!(of);
    let r = app.ask(token, "POST", RUNS_PATH, Some(&more)).await;
    let message = "This session was started by another Hub.";
    assert_error(&r, 409, "STARTED_ELSEWHERE", message);
    let owner = By::Token(Some(launch));
    let r = app.ask(owner, "POST", RUNS_PATH, Some(&more)).await;
    assert_eq!((r.status, &r.json()["session"]), (200, &json!(of)));

    let r = app.ask(token, "DELETE", &path, None).await;
    assert_eq!((r.status, r.body.as_str()), (204, ""));
    for method in ["GET", "DELETE"] {
        let r = app.ask(token, method, &path, None).await;
        assert_error(&r, 404, "RUN_NOT_FOUND", "Run not found.");
    }
}

#[tokio::test(start_paused = true)]
async fn only_with_the_token() {
    let rig = Rig::new();
    let app = rig.app().await;
    let cookie = rig.sign_in(&app).await;
    let run = run_to_new(&rig);
    let asked = [
        ("POST", RUNS_PATH.to_string(), Some(&run)),
        ("GET", path_of(&run), None),
        ("DELETE", path_of(&run), None),
    ];
    for (method, path, body) in &asked {
        let r = app.ask(By::Nobody, method, path, *body).await;
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        let r = app.ask(By::Page(&cookie), method, path, *body).await;
        let message = "This action is only available from the command line.";
        assert_error(&r, 403, "TOKEN_REQUIRED", message);
    }
    rig.fx.clock.advance(LOCK_AFTER_SECS);
    for (method, path, body) in &asked {
        let r = app.ask(By::Page(&cookie), method, path, *body).await;
        assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"));
    }
    assert!(rig.list().await.is_empty());
    assert!(rig.calls().is_empty());
}
