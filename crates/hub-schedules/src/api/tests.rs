use hub_base::testing::{PASSWORD, assert_error};
use serde_json::{Value, json};

use crate::rig::{DAY, HOUR, Rig, START, every_day_at_17, new, once_at_17};
use crate::schedule::{CheckState, LastCheck, LastRun, Note, Now, Outcome, RunState, Target, Work};
use crate::state::{Edit, NewSchedule};

const BUTTONS: [&str; 3] = ["run", "pause", "resume"];

impl Rig {
    async fn sign_in(&self) -> String {
        let set = |conn: &mut rusqlite::Connection| {
            hub_base::auth::set_password(conn, PASSWORD).unwrap();
            Ok(())
        };
        self.env.db.call(set).await.unwrap();
        self.app.sign_in().await
    }

    async fn listed(&self, cookie: &str) -> Value {
        let listed = self.app.as_browser("GET", "/api/schedules", cookie).await;
        assert_eq!(listed.status, 200, "{}", listed.body);
        listed.json()
    }

    async fn pressed(&self, cookie: &str, id: &str, button: &str) -> Value {
        let path = format!("/api/schedules/{id}/{button}");
        let pressed = self.app.as_browser("POST", &path, cookie).await;
        assert_eq!(pressed.status, 200, "{}", pressed.body);
        pressed.json()
    }
}

fn of_a_session() -> NewSchedule {
    NewSchedule {
        target: Target {
            machine: "gone".to_string(),
            machine_name: "BOX".to_string(),
            work: Work::Session("01S".to_string()),
        },
        script: Some(vec!["uv".to_string(), "run".to_string()]),
        script_minutes: 7,
        ..new(once_at_17())
    }
}

#[tokio::test]
async fn the_list_has_every_schedule_and_the_number_of_the_last_event() {
    let rig = Rig::start().await;
    let cookie = rig.sign_in().await;
    let nothing = json!({ "schedules": [], "seq": rig.bus().seq() });
    assert_eq!(rig.listed(&cookie).await, nothing);

    let daily = rig.create(every_day_at_17()).await;
    let once = rig.schedules.create(of_a_session()).await.unwrap().id;
    rig.run(&once, "01A").await;
    let note = Note {
        now: Some(Some(Now::NeedsYou)),
        last_check: Some(LastCheck {
            at: START,
            state: CheckState::Work,
            why: None,
        }),
        last_run: Some(LastRun {
            run: Some("01A".to_string()),
            at: START,
            late: true,
            state: RunState::Working,
            why: None,
            session: Some("01S".to_string()),
        }),
    };
    rig.schedules.note(&once, note).await.unwrap();

    let listed = rig.listed(&cookie).await;
    assert_eq!(listed["seq"], rig.bus().seq());
    let of_id = |id: &str| {
        let all = listed["schedules"].as_array().unwrap();
        all.iter().find(|one| one["id"] == id).unwrap().clone()
    };
    let expected = json!({
        "id": daily, "name": "Daily work", "task": "Run the daily-work skill.",
        "cron": "0 17 * * *", "at": null, "nextAt": START + HOUR,
        "machine": "local", "machineName": "OFFICE-PC", "session": null, "cwd": "/srv",
        "agentId": "A1", "agentName": "Work", "model": null,
        "script": null, "scriptMinutes": 5,
        "paused": null, "now": null, "lastCheck": null, "lastRun": null,
    });
    assert_eq!(of_id(&daily), expected);
    let expected = json!({
        "id": once, "name": "Daily work", "task": "Run the daily-work skill.",
        "cron": null, "at": "2027-01-15T17:00", "nextAt": START + HOUR,
        "machine": "gone", "machineName": "BOX", "session": "01S", "cwd": null,
        "agentId": null, "agentName": null, "model": null,
        "script": ["uv", "run"], "scriptMinutes": 7,
        "paused": null, "now": "needs_you",
        "lastCheck": {"at": START, "state": "work", "why": null},
        "lastRun": {"at": START, "late": true, "state": "working", "why": null, "session": "01S"},
    });
    assert_eq!(of_id(&once), expected);
    assert_eq!(listed["schedules"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn the_buttons_answer_with_the_schedule_as_it_is_then() {
    let rig = Rig::start().await;
    let cookie = rig.sign_in().await;
    let id = rig.create(every_day_at_17()).await;
    let before = rig.listed(&cookie).await["schedules"][0].clone();

    assert_eq!(rig.pressed(&cookie, &id, "run").await, before);
    assert_eq!(rig.waits().await, [(START, true)]);

    let paused = rig.pressed(&cookie, &id, "pause").await;
    assert_eq!(paused["paused"], json!({ "why": null }));
    assert_eq!(paused["nextAt"], Value::Null);
    assert_eq!(rig.pressed(&cookie, &id, "pause").await, paused);

    assert_eq!(rig.pressed(&cookie, &id, "resume").await, before);
    assert_eq!(rig.pressed(&cookie, &id, "resume").await, before);

    let path = format!("/api/schedules/{id}");
    let removed = rig.app.as_browser("DELETE", &path, &cookie).await;
    assert_eq!((removed.status, &*removed.body), (204, ""));
    assert_eq!(rig.listed(&cookie).await["schedules"], json!([]));
}

#[tokio::test]
async fn a_single_time_that_is_over_has_no_next() {
    let rig = Rig::start().await;
    rig.create(once_at_17()).await;
    rig.clock.advance(DAY);
    let cookie = rig.sign_in().await;
    let listed = rig.listed(&cookie).await;
    assert_eq!(listed["schedules"][0]["nextAt"], Value::Null);
}

#[tokio::test]
async fn a_schedule_that_is_not_there_is_not_found() {
    let rig = Rig::start().await;
    let cookie = rig.sign_in().await;
    let buttons = BUTTONS.map(|button| ("POST", format!("/api/schedules/gone/{button}")));
    let remove = ("DELETE", "/api/schedules/gone".to_string());
    for (method, path) in buttons.into_iter().chain([remove]) {
        let answer = rig.app.as_browser(method, &path, &cookie).await;
        assert_error(&answer, 404, "SCHEDULE_NOT_FOUND", "Schedule not found.");
    }
}

#[tokio::test]
async fn every_change_is_told_with_the_whole_schedule() {
    let mut rig = Rig::start().await;
    let cookie = rig.sign_in().await;
    let id = rig.create(every_day_at_17()).await;
    rig.assert_told_the_change(&cookie).await;
    for button in BUTTONS {
        rig.pressed(&cookie, &id, button).await;
        rig.assert_told_the_change(&cookie).await;
    }
    let edit = Edit {
        name: Some("Nightly work".to_string()),
        ..Edit::default()
    };
    rig.schedules.edit(&id, edit).await.unwrap();
    rig.assert_told_the_change(&cookie).await;
    assert!(rig.begin(&id, "01A").await);
    let working = Note {
        now: Some(Some(Now::Working)),
        ..Note::default()
    };
    rig.schedules.note(&id, working).await.unwrap();
    rig.assert_told_the_change(&cookie).await;
    let stopped = Outcome::Stopped;
    rig.schedules.finish(&id, "01A", stopped).await.unwrap();
    rig.assert_told_the_change(&cookie).await;
    rig.schedules.pause(&id, "Gone.").await.unwrap();
    rig.assert_told_the_change(&cookie).await;
    rig.pressed(&cookie, &id, "resume").await;
    rig.told().await;

    rig.clock.advance(HOUR);
    let cookie = rig.app.sign_in().await;
    assert_eq!(rig.waits().await.len(), 1);
    rig.assert_told_the_change(&cookie).await;
    rig.due().await;
    assert_eq!(rig.told().await, []);

    let path = format!("/api/schedules/{id}");
    rig.app.as_browser("DELETE", &path, &cookie).await;
    let removed = ("schedule.removed".to_string(), json!({ "id": id }));
    assert_eq!(rig.told().await, [removed]);
}

impl Rig {
    async fn assert_told_the_change(&mut self, cookie: &str) {
        let now = self.listed(cookie).await["schedules"][0].clone();
        let changed = ("schedule.changed".to_string(), now);
        assert_eq!(self.told().await, [changed]);
    }
}

#[tokio::test]
async fn only_a_signed_in_browser_that_is_not_locked_gets_in() {
    let mut rig = Rig::start().await;
    let cookie = rig.sign_in().await;
    let id = rig.create(every_day_at_17()).await;
    let before = rig.listed(&cookie).await["schedules"].clone();
    rig.told().await;
    let locked = rig.app.as_browser("POST", "/api/lock", &cookie).await;
    assert_eq!(locked.status, 204, "{}", locked.body);

    let buttons = BUTTONS.map(|button| ("POST", format!("/api/schedules/{id}/{button}")));
    let list = ("GET", "/api/schedules".to_string());
    let remove = ("DELETE", format!("/api/schedules/{id}"));
    for (method, path) in buttons.into_iter().chain([list, remove]) {
        let what = format!("{method} {path}");
        let json = hub_base::testing::JSON;
        let answer = rig.app.req(method, &path, &[json], "{}").await;
        assert_eq!(
            (answer.status, &*answer.code()),
            (401, "UNAUTHORIZED"),
            "{what}"
        );
        let answer = rig.app.as_browser(method, &path, &cookie).await;
        assert_eq!((answer.status, &*answer.code()), (423, "LOCKED"), "{what}");
        let bearer = rig.app.bearer();
        let with_token = [("Authorization", &*bearer), json];
        let answer = rig.app.req(method, &path, &with_token, "{}").await;
        assert_eq!(
            (answer.status, &*answer.code()),
            (403, "BROWSER_ONLY"),
            "{what}"
        );
    }
    assert_eq!(rig.told().await, []);
    assert_eq!(rig.waits().await, []);
    let cookie = rig.app.sign_in().await;
    assert_eq!(rig.listed(&cookie).await["schedules"], before);
}
