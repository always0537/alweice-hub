use std::sync::Arc;

use super::*;
use crate::machines::tests::{ForwardControl, Harness, a_wait, harness, m1, row};
use crate::self_update::StartFailure;
use crate::state::tests::{answer_of, browser, comes_true, refused, state_with};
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
    forwards: Vec<ForwardControl>,
    updater: Arc<FakeUpdater>,
    sessions: Arc<FakeSessions>,
    state: MachinesState,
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
            forwards: Vec::new(),
            updater,
            sessions,
            state,
        }
    }

    async fn post(&self, body: Value) -> (u16, Value) {
        let body = Ok(Bytes::from(body.to_string()));
        answer_of(update(State(self.state.clone()), browser(), body).await).await
    }

    async fn press(&self, button: Button, machine: &str) -> (u16, Value) {
        let body = Ok(Bytes::from(json!({ "machine": machine }).to_string()));
        answer_of(press(&self.state, browser(), body, button).await).await
    }

    fn local(&self) -> Option<UpdateResult> {
        self.state.self_update.current()
    }

    async fn until(&self, what: &str, is_so: impl Fn() -> bool) {
        assert!(comes_true(is_so).await, "{what}: {:?}", self.local());
    }

    async fn until_it_waits(&self) {
        let waits = || matches!(self.local(), Some(UpdateResult::Waiting(_)));
        self.until("it waits", waits).await;
    }

    async fn behind() -> Fixture {
        let mut f = Fixture::new().await;
        f.updater.set_latest(Some(TO));
        for id in ["m1", "m2"] {
            let forward = f.h.connected(id, &format!("hub-{id}")).await;
            f.forwards.push(forward);
            f.h.can_wait(id);
        }
        f.sessions.set_working(&["01A"]);
        f.updater
            .set_ready(TO, vec![Some(UpdateResult::INSTALLING)]);
        f
    }

    async fn waiting_with(machines: &[&str]) -> Fixture {
        let f = Fixture::behind().await;
        let answer = f.post(json!({ "machines": machines })).await;
        let accepted = json!({"local": true, "machines": machines});
        assert_eq!(answer, (202, accepted));
        f.until_it_waits().await;
        f
    }

    fn plan(&self) -> Option<Value> {
        let text = std::fs::read_to_string(self.h.dir.path().join(PLAN_FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn batch(&self) -> (bool, Vec<MachineId>, bool) {
        let batch = self.state.updates.batch().unwrap();
        (batch.local, batch.machines, batch.started)
    }

    fn held_by(&self) -> Option<MachineId> {
        match self.local() {
            Some(UpdateResult::Waiting(wait)) => wait.held_by,
            other => panic!("{other:?}"),
        }
    }

    fn put_remote(&self, id: &str, update: UpdateResult) {
        self.h.put_update_of(id, update);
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
    let before = f.updater.discards();
    assert_eq!(f.press(Button::Cancel, LOCAL).await, (202, json!({})));
    assert_eq!(f.local(), Some(UpdateResult::Canceled));
    f.until("the clean-up", || f.updater.discards() > before)
        .await;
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

fn updating() -> (u16, Value) {
    refused(409, "UPDATE_RUNNING", ALREADY_UPDATING)
}

#[tokio::test(start_paused = true)]
async fn the_plan_is_written_before_the_install() {
    let mut f = Fixture::waiting_with(&["m1"]).await;
    assert_eq!(f.plan(), None);
    assert_eq!(f.batch(), (true, vec![m1()], false));
    f.sessions.stops("01A");
    f.until("the install", || f.updater.installs() == 1).await;
    let id = f.state.updates.batch().unwrap().id;
    assert_eq!(f.plan(), Some(json!({"batch": id, "machines": ["m1"]})));
    assert_eq!(f.batch(), (true, vec![m1()], false));
    f.h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn cancelling_this_hub_cancels_the_batch() {
    let mut f = Fixture::waiting_with(&["m1", "m2"]).await;
    assert_eq!(f.press(Button::Cancel, LOCAL).await.0, 202);
    f.until("the end of the batch", || f.batch().2).await;
    for id in ["m1", "m2"] {
        let update = update_of(&f.state, &id.to_string());
        assert_eq!(update, Some(UpdateResult::Canceled));
    }
    assert_eq!(f.plan(), None);
    f.h.settle().await;
    f.h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn this_hub_waits_for_a_remote_install() {
    for press_now in [false, true] {
        let mut f = Fixture::waiting_with(&["m1"]).await;
        for update in [UpdateResult::PREPARING, UpdateResult::INSTALLING] {
            f.put_remote("m2", update);
            f.h.settle().await;
            assert_eq!(f.held_by(), None);
        }
        if press_now {
            assert_eq!(f.press(Button::Now, LOCAL).await.0, 202);
        } else {
            f.sessions.stops("01A");
        }
        f.until("the hold", || f.held_by().is_some()).await;
        assert_eq!(f.held_by().as_deref(), Some("m2"));
        assert_eq!(f.press(Button::Now, LOCAL).await, updating());
        assert_eq!(f.updater.installs(), 0);
        f.put_remote("m2", UpdateResult::failed("boom"));
        f.until("the install", || f.updater.installs() == 1).await;
    }

    let f = Fixture::waiting_with(&["m1"]).await;
    f.put_remote("m2", UpdateResult::INSTALLING);
    f.sessions.stops("01A");
    f.until("the hold", || f.held_by().is_some()).await;
    assert_eq!(f.press(Button::Cancel, LOCAL).await.0, 202);
    assert_eq!(f.local(), Some(UpdateResult::Canceled));

    let f = Fixture::waiting_with(&["m1"]).await;
    f.put_remote("m2", UpdateResult::PREPARING);
    f.sessions.stops("01A");
    f.until("the install", || f.updater.installs() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn another_machine_joins_the_wait() {
    let f = Fixture::behind().await;
    f.updater.set_results(vec![Some(UpdateResult::PREPARING)]);
    let joins = json!({"local": true, "machines": ["m1"]});
    assert_eq!(f.post(json!({"machines": ["m1"]})).await, (202, joins));
    let id = f.state.updates.batch().unwrap().id;
    let joins = json!({"local": true, "machines": ["m2"]});
    assert_eq!(f.post(json!({"machines": ["m2"]})).await, (202, joins));
    let both = vec![m1(), "m2".to_string()];
    assert_eq!(f.batch(), (true, both.clone(), false));

    f.updater
        .set_ready(TO, vec![Some(UpdateResult::INSTALLING)]);
    f.until_it_waits().await;
    assert_eq!(f.post(json!({"machines": ["m2"]})).await.0, 202);
    assert_eq!(f.batch(), (true, both.clone(), false));
    assert_eq!(f.updater.prepares(), 1);
    f.sessions.stops("01A");
    f.until("the install", || f.updater.installs() == 1).await;
    assert_eq!(f.plan(), Some(json!({"batch": id, "machines": both})));
    assert_eq!(f.post(json!({"machines": ["m1"]})).await, updating());
}

#[tokio::test(start_paused = true)]
async fn a_machine_joins_an_update_another_hub_asked_for() {
    let f = Fixture::behind().await;
    let begun = f.state.self_update.begin(AskedBy::Hub).await;
    assert_eq!(begun, Begin::Started);
    f.until_it_waits().await;
    assert_eq!(f.post(json!({"machines": ["m1"]})).await.0, 202);
    assert_eq!(f.batch(), (true, vec![m1()], false));
    assert_eq!(f.updater.prepares(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_batch_after_an_ended_one_is_a_new_one() {
    let mut f = Fixture::waiting_with(&["m1"]).await;
    let first = f.state.updates.batch().unwrap().id;
    f.state.self_update.press(Button::Cancel).unwrap();
    assert_eq!(f.post(json!({"machines": ["m2"]})).await.0, 202);
    assert_ne!(f.state.updates.batch().unwrap().id, first);
    assert_eq!(f.batch(), (true, vec!["m2".to_string()], false));
    let canceled = Some(UpdateResult::Canceled);
    assert_eq!(update_of(&f.state, &m1()), canceled);
    f.h.settle().await;
    f.h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_wait_holds_up_no_other() {
    let mut f = Fixture::behind().await;
    f.updater.set_latest(None);
    assert_eq!(f.post(json!({"local": true})).await.0, 202);
    f.until_it_waits().await;
    assert_eq!(f.post(json!({"machines": ["m1"]})).await.0, 202);
    f.h.expect_update_post().await;
    assert!(matches!(f.local(), Some(UpdateResult::Waiting(_))));
    assert_eq!(f.updater.installs(), 0);

    let mut f = Fixture::behind().await;
    f.updater.set_latest(None);
    f.put_remote("m1", a_wait());
    assert_eq!(f.post(json!({"machines": ["m2"]})).await.0, 202);
    f.h.expect_update_post().await;
    assert_eq!(f.post(json!({"local": true})).await.0, 202);
}

#[tokio::test(start_paused = true)]
async fn the_same_machine_cannot_be_updated_twice() {
    let f = Fixture::behind().await;
    f.updater.set_results(vec![Some(UpdateResult::PREPARING)]);
    let local = json!({"local": true});
    assert_eq!(f.post(local.clone()).await.0, 202);
    for update in ["preparing", "waiting"] {
        assert_eq!(f.post(local.clone()).await, updating(), "{update}");
        let with_a_machine = json!({"local": true, "machines": ["m1"]});
        assert_eq!(f.post(with_a_machine).await, updating(), "{update}");
        let begun = f.state.self_update.begin(AskedBy::Hub).await;
        assert_eq!(begun, Begin::Running, "{update}");
        f.updater
            .set_ready(TO, vec![Some(UpdateResult::INSTALLING)]);
        f.until_it_waits().await;
    }
    for update in [UpdateResult::PREPARING, a_wait()] {
        f.put_remote("m1", update.clone());
        for body in [
            json!({"machines": ["m1"]}),
            json!({"machines": ["m2", "m1"]}),
        ] {
            assert_eq!(f.post(body).await, updating(), "{update:?}");
        }
    }
    assert_eq!(f.updater.prepares(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_plan_that_cannot_be_written() {
    let mut f = Fixture::waiting_with(&["m1"]).await;
    std::fs::create_dir(f.h.dir.path().join(PLAN_FILE)).unwrap();
    f.sessions.stops("01A");
    let failed = || matches!(f.local(), Some(UpdateResult::Failed { .. }));
    f.until("the failure", failed).await;
    let Some(UpdateResult::Failed { message, .. }) = f.local() else {
        unreachable!();
    };
    let start = format!("Couldn't write {PLAN_FILE}: ");
    assert!(message.starts_with(&start), "{message}");
    assert_eq!((f.sessions.went_on(), f.updater.installs()), (1, 0));
    f.until("the end of the batch", || f.batch().2).await;
    f.h.settle().await;
    f.h.no_more_calls();
}

fn up_to_date() -> UpdateResult {
    UpdateResult::UpToDate { version: TO.into() }
}

fn done() -> UpdateResult {
    UpdateResult::Done {
        from: Some("0.7.0".into()),
        to: TO.into(),
    }
}

fn not_started_here() -> UpdateResult {
    UpdateResult::Failed {
        step: Some("verify".into()),
        message: "The new version did not start.".into(),
        log: Some("update.log".into()),
        kept: Some("0.7.0".into()),
        rollback_failed: false,
    }
}

impl Fixture {
    async fn without_latest() -> Fixture {
        let f = Fixture::behind().await;
        f.updater.set_latest(None);
        f
    }

    fn update_of(&self, id: &str) -> Option<UpdateResult> {
        update_of(&self.state, &id.to_string())
    }

    async fn asks_nothing_of_the_others(&mut self) {
        let asked = self.h.next_within(Duration::from_secs(60)).await;
        assert!(asked.is_none(), "{asked:?}");
    }

    async fn m1_updated(&mut self) {
        let answer = self.post(json!({"machines": ["m1"]})).await;
        let accepted = json!({"local": false, "machines": ["m1"]});
        assert_eq!(answer, (202, accepted));
        self.h.expect_update_post().await;
        self.h.poll_finds(json!(up_to_date())).await;
        self.h.read_again("tok-1").await;
        assert_eq!(self.update_of("m1"), Some(up_to_date()));
    }
}

#[tokio::test(start_paused = true)]
async fn remote_machines_update_together() {
    let mut f = Fixture::without_latest().await;
    let both = json!({"local": false, "machines": ["m1", "m2"]});
    assert_eq!(f.post(both.clone()).await, (202, both));
    for _ in 0..2 {
        f.h.expect_update_post().await;
    }
    assert_eq!(f.updater.prepares(), 0);
    assert_eq!(f.plan(), None);
    let id = f.state.updates.batch().unwrap().id;
    assert!(ulid::Ulid::from_string(&id).is_ok(), "{id}");
    assert_eq!(f.batch(), (false, vec![m1(), "m2".to_string()], true));
    for id in ["m1", "m2"] {
        assert_eq!(f.update_of(id), Some(UpdateResult::PREPARING));
    }
}

#[tokio::test(start_paused = true)]
async fn this_hub_alone_updates_whatever_latest_says() {
    let mut f = Fixture::without_latest().await;
    f.sessions.set_working(&[]);
    let alone = json!({"local": true, "machines": []});
    assert_eq!(f.post(alone.clone()).await, (202, alone));
    assert_eq!(f.updater.prepares(), 1);
    f.until("the install", || f.updater.installs() == 1).await;
    let id = f.state.updates.batch().unwrap().id;
    assert_eq!(f.plan(), Some(json!({"batch": id, "machines": []})));
    f.asks_nothing_of_the_others().await;
}

#[tokio::test(start_paused = true)]
async fn up_to_date_here_goes_on_with_the_remote_machines() {
    let mut f = Fixture::waiting_with(&["m1"]).await;
    f.sessions.stops("01A");
    f.until("the plan", || f.plan().is_some()).await;
    f.updater.set_results(vec![Some(up_to_date())]);
    f.h.expect_update_post().await;
    f.until("the end of the batch", || f.batch().2).await;
    assert_eq!(f.plan(), None);
    assert_eq!(f.local(), Some(up_to_date()));
    assert_eq!(f.update_of("m1"), Some(UpdateResult::PREPARING));
}

#[tokio::test(start_paused = true)]
async fn a_failed_update_here_leaves_the_remote_machines_alone() {
    let mut f = Fixture::waiting_with(&["m1"]).await;
    f.sessions.stops("01A");
    f.until("the plan", || f.plan().is_some()).await;
    f.updater.set_results(vec![Some(not_started_here())]);
    f.until("the end of the batch", || f.batch().2).await;
    assert_eq!(f.local(), Some(not_started_here()));
    assert_eq!(f.plan(), None);
    f.asks_nothing_of_the_others().await;
    assert_eq!(f.update_of("m1"), None);
}

#[tokio::test(start_paused = true)]
async fn an_update_here_that_cannot_start_keeps_the_batch_before() {
    let mut f = Fixture::without_latest().await;
    f.m1_updated().await;
    let before = f.state.updates.batch();
    let busy = "Another install or uninstall is running. Try again when it finishes.";
    for (failure, answer) in [
        (
            StartFailure::Busy(busy.to_string()),
            refused(409, "UPDATE_RUNNING", busy),
        ),
        (
            StartFailure::Other("boom".to_string()),
            refused(424, "UPDATE_START_FAILED", "boom"),
        ),
    ] {
        f.updater.set_start(Some(failure));
        assert_eq!(f.post(json!({"local": true})).await, answer);
        assert_eq!(f.plan(), None);
        assert_eq!(f.state.updates.batch(), before);
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_here_that_cannot_start_leaves_no_batch() {
    let f = Fixture::without_latest().await;
    let boom = StartFailure::Other("boom".to_string());
    f.updater.set_start(Some(boom));
    let answer = f.post(json!({"local": true})).await;
    assert_eq!(answer, refused(424, "UPDATE_START_FAILED", "boom"));
    assert_eq!(f.plan(), None);
    assert_eq!(f.state.updates.batch(), None);
}

#[tokio::test(start_paused = true)]
async fn nothing_else_while_this_hub_updates() {
    let mut f = Fixture::without_latest().await;
    let installing = UpdateResult::INSTALLING;
    f.updater.set_results(vec![Some(installing.clone())]);
    assert_eq!(f.post(json!({"local": true})).await.0, 202);
    f.until("the install", || f.local().as_ref() == Some(&installing))
        .await;
    assert_eq!(f.post(json!({"machines": ["m1"]})).await, updating());
    f.asks_nothing_of_the_others().await;
}

#[tokio::test(start_paused = true)]
async fn this_hub_waits_for_the_remote_updates() {
    let mut f = Fixture::without_latest().await;
    f.put_remote("m1", UpdateResult::INSTALLING);
    let alone = json!({"local": true, "machines": []});
    assert_eq!(f.post(alone).await, updating());
    f.updater.set_latest(Some(TO));
    assert_eq!(f.post(json!({"machines": ["m2"]})).await, updating());
    assert_eq!(f.updater.prepares(), 0);
    f.asks_nothing_of_the_others().await;
}

#[tokio::test(start_paused = true)]
async fn this_hubs_update_is_said_as_machine_update() {
    let f = Fixture::new().await;
    f.updater.set_results(vec![Some(UpdateResult::PREPARING)]);
    assert_eq!(f.post(json!({"local": true})).await.0, 202);
    f.updater.set_results(vec![Some(up_to_date())]);
    let said = || f.h.events.lock().unwrap().clone();
    f.until("both", || said().len() == 2).await;
    let preparing = json!({"id": "local", "status": "running", "phase": "preparing"});
    let ended = json!({"id": "local", "status": "up_to_date", "version": TO});
    let expected = [preparing, ended].map(|data| ("machine.update".to_string(), data));
    assert_eq!(said(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_new_batch_takes_the_place_of_the_last() {
    let mut f = Fixture::without_latest().await;
    f.m1_updated().await;
    let first = f.state.updates.batch().unwrap();
    assert_eq!(f.post(json!({"machines": ["m1"]})).await.0, 202);
    let second = f.state.updates.batch().unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!((second.machines, second.started), (vec![m1()], true));
}

struct Restarted {
    f: Fixture,
    batch: &'static str,
}

impl Restarted {
    async fn with(result: Option<UpdateResult>) -> Restarted {
        let batch = "01JTESTBATCH00000000000000";
        let mut h = harness(vec![row("m1", 1), row("m2", 2)]);
        let plan = Plan {
            batch: batch.to_string(),
            machines: vec![m1(), "m2".to_string()],
        };
        write_plan(h.dir.path(), &plan).await.unwrap();
        let updater: Arc<FakeUpdater> = Arc::default();
        updater.set_results(vec![result]);
        let state = state_with(&h, updater.clone()).await;
        let forwards = vec![h.connected("m1", "hub-m1").await];
        let lost = crate::machines::Reason::Disconnected;
        h.machines.disconnect(&"m2".to_string(), lost).await;
        state.follow();
        let f = Fixture {
            h,
            forwards,
            updater,
            sessions: Arc::default(),
            state,
        };
        Restarted { f, batch }
    }

    async fn dropped(result: Option<UpdateResult>) {
        let Restarted { mut f, batch } = Restarted::with(result.clone()).await;
        f.until("the end of the batch", || f.batch().2).await;
        assert_eq!(f.state.updates.batch().unwrap().id, batch);
        assert_eq!(f.plan(), None);
        assert_eq!(f.local(), result);
        f.asks_nothing_of_the_others().await;
        for id in ["m1", "m2"] {
            assert_eq!(f.update_of(id), None, "{id}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn after_this_hub_restarted_without_a_result_the_plan_is_dropped() {
    Restarted::dropped(None).await;
}

#[tokio::test(start_paused = true)]
async fn after_this_hub_restarted_failed_the_plan_is_dropped() {
    Restarted::dropped(Some(not_started_here())).await;
}

#[tokio::test(start_paused = true)]
async fn after_this_hub_restarted_the_batch_waits_for_the_update_still_running() {
    let installing = Some(UpdateResult::INSTALLING);
    let Restarted { mut f, batch } = Restarted::with(installing).await;
    f.asks_nothing_of_the_others().await;
    let plan = json!({"batch": batch, "machines": ["m1", "m2"]});
    assert_eq!(f.plan(), Some(plan));
    assert!(!f.batch().2);

    f.updater.set_results(vec![Some(done())]);
    f.h.expect_update_post().await;
    f.until("the end of the batch", || f.batch().2).await;
    assert_eq!(f.plan(), None);
    let not_connected = UpdateResult::failed(NOT_CONNECTED);
    assert_eq!(f.update_of("m2"), Some(not_connected));
}

async fn m1_lost_and_back(found: Value) -> Fixture {
    let mut f = Fixture::without_latest().await;
    let both = json!({"machines": ["m1", "m2"]});
    assert_eq!(f.post(both).await.0, 202);
    for _ in 0..2 {
        f.h.expect_update_post().await;
    }
    f.h.settle().await;
    let lost = crate::machines::Reason::Disconnected;
    f.h.machines.disconnect(&m1(), lost).await;
    f.h.poll_finds(json!(done())).await;
    f.h.read_again("tok-1").await;
    assert_eq!(f.update_of("m2"), Some(done()));
    assert_eq!(f.update_of("m1"), None);
    assert!(f.batch().2);

    f.h.events.lock().unwrap().clear();
    let forward = f.h.connected("m1", "hub-m1").await;
    f.forwards.push(forward);
    f.h.poll_finds(found).await;
    f
}

#[tokio::test(start_paused = true)]
async fn a_machine_of_the_batch_connected_again_gets_the_result_its_remote_core_kept() {
    let f = m1_lost_and_back(json!(done())).await;
    assert_eq!(f.update_of("m1"), Some(done()));
    let mut said = f.h.events.lock().unwrap().clone();
    said.retain(|(kind, _)| kind == "machine.update");
    let mut told = json!(done());
    told["id"] = json!("m1");
    assert_eq!(said, [("machine.update".to_string(), told)]);
}

#[tokio::test(start_paused = true)]
async fn a_machine_of_the_batch_whose_remote_core_kept_no_result_stays_without_one() {
    let mut f = m1_lost_and_back(Value::Null).await;
    f.asks_nothing_of_the_others().await;
    assert_eq!(f.update_of("m1"), None);
    assert_eq!(f.h.view("m1").state, MachineState::Connected);
    assert!(f.batch().2);
}

#[tokio::test(start_paused = true)]
async fn a_machine_is_updating_from_the_moment_its_sessions_are_to_stop() {
    let f = Fixture::behind().await;
    let updating = || ["local", "m1", "m2"].map(|machine| f.state.is_updating(machine));
    assert_eq!(updating(), [false, false, false]);
    f.put_remote("m1", a_wait());
    assert_eq!(updating(), [false, true, false]);
    f.put_remote("m1", UpdateResult::Canceled);
    assert_eq!(f.post(json!({"local": true})).await.0, 202);
    f.until_it_waits().await;
    assert_eq!(updating(), [true, false, false]);
    f.state.self_update.press(Button::Cancel).unwrap();
    assert_eq!(updating(), [false, false, false]);
}
