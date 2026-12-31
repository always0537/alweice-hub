use std::sync::Arc;

use super::*;
use crate::machines::tests::{Harness, harness, m1, row};
use crate::state::tests::state_with;
use crate::testing::{FakeSessions, FakeUpdater};

fn is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> { v.split('.').map(|n| n.parse().ok()).collect() };
    matches!((parse(a), parse(b)), (Some(a), Some(b)) if a > b)
}

fn view(state: MachineState, remote_version: Option<&str>) -> MachineView {
    MachineView {
        id: "m".to_string(),
        name: "m".to_string(),
        target: "wc@box".to_string(),
        os: "linux".to_string(),
        state,
        reason: None,
        actions: Vec::new(),
        warnings: Vec::new(),
        compatible: true,
        remote_version: remote_version.map(str::to_string),
        remote_api: Some(API_VERSION),
        features: Vec::new(),
        held_build: None,
    }
}

#[test]
fn this_machine_is_behind_a_newer_latest_only() {
    assert!(local_has_update("0.8.0", Some("0.9.0"), &is_newer));
    assert!(!local_has_update("0.9.0", Some("0.9.0"), &is_newer));
    assert!(!local_has_update("1.0.0", Some("0.9.0"), &is_newer));
    assert!(!local_has_update("0.8.0", None, &is_newer));
}

#[test]
fn each_machine_is_held_against_latest_and_this_machine() {
    let (local, latest) = ("0.8.0", Some("0.9.0"));
    let cases = [
        (view(MachineState::Connected, Some("0.8.0")), (true, false)),
        (view(MachineState::Connected, Some("0.9.0")), (false, true)),
        (view(MachineState::Connected, Some("1.0.0")), (false, true)),
        (view(MachineState::Offline, Some("0.8.0")), (false, false)),
        (
            view(MachineState::Connecting, Some("0.8.0")),
            (false, false),
        ),
        (view(MachineState::Connected, None), (false, false)),
    ];
    for (view, flags) in cases {
        assert_eq!(
            machine_flags(&view, local, latest, &is_newer),
            flags,
            "{view:?}"
        );
    }
}

#[test]
fn without_latest_nothing_has_an_update() {
    for remote in ["0.8.0", "0.9.0", "1.0.0"] {
        let (has_update, _) = machine_flags(
            &view(MachineState::Connected, Some(remote)),
            "0.8.0",
            None,
            &is_newer,
        );
        assert!(!has_update, "{remote}");
    }
    assert_eq!(
        machine_flags(
            &view(MachineState::Connected, Some("1.0.0")),
            "0.8.0",
            None,
            &is_newer
        ),
        (false, true)
    );
}

fn wanted_of(body: &str) -> Result<Wanted, ApiError> {
    wanted(Ok(Bytes::from(body.to_string())))
}

#[test]
fn local_and_machines_may_be_left_out() {
    assert_eq!(
        wanted_of("{}").unwrap(),
        Wanted {
            local: false,
            machines: vec![]
        }
    );
    assert_eq!(
        wanted_of(r#"{"local":true}"#).unwrap(),
        Wanted {
            local: true,
            machines: vec![]
        }
    );
}

#[test]
fn a_machine_given_twice_counts_once_where_first_given() {
    assert_eq!(
        wanted_of(r#"{"machines":["m2","m1","m2","m1"]}"#)
            .unwrap()
            .machines,
        ["m2", "m1"]
    );
}

#[test]
fn a_field_of_the_wrong_type_is_a_bad_request() {
    for body in [
        r#"{"local":"yes"}"#,
        r#"{"local":null}"#,
        r#"{"machines":"m1"}"#,
        r#"{"machines":[1]}"#,
        r#"{"machines":["m1",null]}"#,
        "[]",
        "not json",
    ] {
        assert_eq!(wanted_of(body).unwrap_err().code, "BAD_REQUEST", "{body}");
    }
}

#[tokio::test]
async fn a_plan_is_read_back_as_written_and_leaves_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    assert_eq!(read_plan(dir.path(), &log), None);
    let plan = Plan {
        batch: "01JBATCH".to_string(),
        machines: vec!["m1".to_string(), "m2".to_string()],
    };
    write_plan(dir.path(), &plan).await.unwrap();
    let text = std::fs::read_to_string(dir.path().join(PLAN_FILE)).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"batch": "01JBATCH", "machines": ["m1", "m2"]})
    );
    assert_eq!(read_plan(dir.path(), &log), Some(plan));
    let left: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(PLAN_FILE))
        .collect();
    assert_eq!(left, [PLAN_FILE]);
}

#[test]
fn a_plan_that_cannot_be_read_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    for text in [
        "{",
        r#"{"batch":1,"machines":[]}"#,
        r#"{"machines":["m1"]}"#,
    ] {
        std::fs::write(dir.path().join(PLAN_FILE), text).unwrap();
        assert_eq!(read_plan(dir.path(), &log), None, "{text}");
        assert!(!dir.path().join(PLAN_FILE).exists(), "{text}");
    }
}

#[test]
fn a_plan_left_behind_is_a_batch_of_this_machine_and_those() {
    let updates = Updates::new(Some(Plan {
        batch: "01JBATCH".to_string(),
        machines: vec!["m1".to_string()],
    }));
    assert_eq!(
        updates.batch(),
        Some(Batch {
            id: "01JBATCH".to_string(),
            local: true,
            machines: vec!["m1".to_string()],
            started: false,
        })
    );
    assert_eq!(Updates::new(None).batch(), None);
}

#[test]
fn only_the_batch_of_the_plan_that_ended_has_started() {
    let updates = Updates::new(Some(Plan {
        batch: "01JBATCH".to_string(),
        machines: vec!["m1".to_string()],
    }));
    updates.plan_ended("01JOTHER");
    assert_eq!(updates.batch().map(|b| b.started), Some(false));
    updates.plan_ended("01JBATCH");
    assert_eq!(updates.batch().map(|b| b.started), Some(true));
    let none = Updates::new(None);
    none.plan_ended("01JBATCH");
    assert_eq!(none.batch(), None);
}

const TO: &str = "9.9.9";

struct Fixture {
    h: Harness,
    updater: Arc<FakeUpdater>,
    sessions: Arc<FakeSessions>,
    state: MachinesState,
}

fn cookie() -> Option<Extension<Auth>> {
    let id_hash = "a".to_string();
    Some(Extension(Auth::Cookie { id_hash }))
}

async fn answer_of(response: Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    let body = serde_json::from_slice(&body.unwrap()).unwrap();
    (status, body)
}

fn refused(status: u16, code: &str, message: &str) -> (u16, Value) {
    let body = json!({"error": {"code": code, "message": message}});
    (status, body)
}

fn not_waiting() -> (u16, Value) {
    refused(409, "NOT_WAITING", "This update isn't waiting.")
}

impl Fixture {
    async fn new() -> Fixture {
        let h = harness(vec![row("m1", 1), row("m2", 2)]);
        let updater: Arc<FakeUpdater> = Arc::default();
        let sessions: Arc<FakeSessions> = Arc::default();
        let state = state_with(&h, updater.clone()).await;
        state.set_sessions_for_update(sessions.clone());
        state.follow();
        state.self_update.taken_over().await;
        Fixture {
            h,
            updater,
            sessions,
            state,
        }
    }

    async fn post(&self, body: Value) -> (u16, Value) {
        let body = Ok(Bytes::from(body.to_string()));
        answer_of(update(State(self.state.clone()), cookie(), body).await).await
    }

    async fn press(&self, button: Button, machine: &str) -> (u16, Value) {
        let body = Ok(Bytes::from(json!({ "machine": machine }).to_string()));
        answer_of(press(&self.state, cookie(), body, button).await).await
    }

    fn local(&self) -> Option<UpdateResult> {
        self.state.self_update.current()
    }

    async fn until(&self, what: &str, is_so: impl Fn() -> bool) {
        let all = tokio::time::timeout(Duration::from_secs(60), async {
            while !is_so() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        all.await
            .unwrap_or_else(|_| panic!("{what}: {:?}", self.local()));
    }

    async fn until_it_waits(&self) {
        let waits = || matches!(self.local(), Some(UpdateResult::Waiting(_)));
        self.until("it waits", waits).await;
    }

    async fn waiting() -> Fixture {
        let f = Fixture::new().await;
        f.sessions.set_working(&["01A"]);
        f.updater
            .set_ready(TO, vec![Some(UpdateResult::INSTALLING)]);
        let (status, body) = f.post(json!({"local": true})).await;
        assert_eq!(status, 202, "{body}");
        f.until_it_waits().await;
        f
    }
}

#[tokio::test(start_paused = true)]
async fn update_now() {
    let f = Fixture::waiting().await;
    assert_eq!(f.press(Button::Now, LOCAL).await, (202, json!({})));
    assert_eq!(f.local(), Some(UpdateResult::INSTALLING));
    f.until("the install", || f.updater.installs() == 1).await;
    assert_eq!(f.sessions.went_on(), 0);
    assert_eq!(f.press(Button::Now, LOCAL).await, not_waiting());
}

#[tokio::test(start_paused = true)]
async fn cancel_an_update() {
    let f = Fixture::waiting().await;
    assert_eq!(f.press(Button::Cancel, LOCAL).await, (202, json!({})));
    assert_eq!(f.local(), Some(UpdateResult::Canceled));
    f.until("the clean-up", || f.updater.discards() == 1).await;
    assert_eq!(f.sessions.went_on(), 1);
    f.sessions.stops("01A");
    assert_eq!(f.press(Button::Cancel, LOCAL).await, not_waiting());
    assert_eq!(f.updater.installs(), 0);
}

#[tokio::test(start_paused = true)]
async fn there_must_be_a_wait() {
    let mut f = Fixture::new().await;
    let _forward = f.h.connected("m1", "hub-m1").await;
    let offline = "This machine is offline. Reconnect it first.";
    let unknown = ApiError::machine_not_found();
    for button in [Button::Now, Button::Cancel] {
        assert_eq!(f.press(button, LOCAL).await, not_waiting());
        assert_eq!(f.press(button, &m1()).await, not_waiting());
        let answer = f.press(button, "m2").await;
        assert_eq!(answer, refused(503, "MACHINE_OFFLINE", offline));
        let answer = f.press(button, "nope").await;
        assert_eq!(answer, refused(404, unknown.code, &unknown.message));
    }
    f.updater.set_results(vec![Some(UpdateResult::PREPARING)]);
    assert_eq!(f.post(json!({"local": true})).await.0, 202);
    for stage in [UpdateResult::PREPARING, UpdateResult::INSTALLING] {
        f.updater.set_results(vec![Some(stage.clone())]);
        f.until("the stage", || f.local().as_ref() == Some(&stage))
            .await;
        for button in [Button::Now, Button::Cancel] {
            assert_eq!(f.press(button, LOCAL).await, not_waiting(), "{stage:?}");
        }
    }
}
