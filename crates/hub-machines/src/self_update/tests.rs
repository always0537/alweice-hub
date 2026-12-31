use std::collections::VecDeque;
use std::sync::Mutex as StdMutex;

use tokio::time::Instant;

use super::*;
use crate::testing::sessions::working;
use crate::testing::{Asked, FakeSessions, FakeUpdater};

struct Fake {
    start: StdMutex<Result<(), StartFailure>>,
    results: StdMutex<VecDeque<Option<UpdateResult>>>,
    starts: StdMutex<usize>,
    clears: StdMutex<usize>,
    reads: StdMutex<Vec<Instant>>,
    calls: StdMutex<Vec<&'static str>>,
}

impl Fake {
    fn new(results: Vec<Option<UpdateResult>>) -> Arc<Fake> {
        Arc::new(Fake {
            start: StdMutex::new(Ok(())),
            results: StdMutex::new(results.into()),
            starts: StdMutex::new(0),
            clears: StdMutex::new(0),
            reads: StdMutex::new(Vec::new()),
            calls: StdMutex::new(Vec::new()),
        })
    }

    fn failing(failure: StartFailure) -> Arc<Fake> {
        let fake = Fake::new(vec![None]);
        *fake.start.lock().unwrap() = Err(failure);
        fake
    }

    fn starts(&self) -> usize {
        *self.starts.lock().unwrap()
    }

    fn clears(&self) -> usize {
        *self.clears.lock().unwrap()
    }

    fn reads(&self) -> Vec<Instant> {
        self.reads.lock().unwrap().clone()
    }
}

impl Updater for Fake {
    fn latest(&self) -> Option<String> {
        None
    }

    fn check(&self) {}

    fn is_newer(&self, _: &str, _: &str) -> bool {
        false
    }

    fn prepare(&self, _: AskedBy) -> Result<(), StartFailure> {
        *self.starts.lock().unwrap() += 1;
        self.calls.lock().unwrap().push("prepare");
        self.start.lock().unwrap().clone()
    }

    fn install(&self, _: &str, _: AskedBy) -> Result<(), StartFailure> {
        unreachable!()
    }

    fn discard(&self) {}

    fn installing(&self) -> bool {
        false
    }

    fn result(&self) -> Option<Progress> {
        self.reads.lock().unwrap().push(Instant::now());
        let mut results = self.results.lock().unwrap();
        let result = if results.len() > 1 {
            results.pop_front().unwrap()
        } else {
            results.front().cloned().flatten()
        };
        result.map(Progress::from)
    }

    fn clear(&self) {
        std::thread::sleep(std::time::Duration::from_millis(50));
        *self.clears.lock().unwrap() += 1;
        self.calls.lock().unwrap().push("clear");
    }

    fn release(&self, _: &str) -> Release {
        Release::Off
    }
}

struct Alone;

#[async_trait]
impl AroundTheInstall for Alone {
    fn held_by(&self) -> Option<MachineId> {
        None
    }

    fn changes(&self) -> watch::Receiver<()> {
        watch::channel(()).1
    }

    async fn before(&self) -> Result<(), String> {
        Ok(())
    }
}

fn done() -> UpdateResult {
    UpdateResult::Done {
        from: Some("0.8.0".into()),
        to: "0.9.0".into(),
    }
}

fn self_update(fake: &Arc<Fake>) -> SelfUpdate {
    SelfUpdate::new(fake.clone(), Arc::new(Alone))
}

async fn ended(update: &SelfUpdate) -> Option<UpdateResult> {
    tokio::time::timeout(Duration::from_secs(60), update.ended())
        .await
        .expect("the update never ended")
}

#[tokio::test(start_paused = true)]
async fn begin_starts_once_and_says_running_the_second_time() {
    let fake = Fake::new(vec![Some(UpdateResult::INSTALLING)]);
    let update = self_update(&fake);
    assert_eq!(update.begin(AskedBy::Web).await, Begin::Started);
    assert_eq!(update.current(), Some(UpdateResult::PREPARING));
    assert_eq!(update.begin(AskedBy::Web).await, Begin::Running);
    assert_eq!(fake.starts(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_start_says_why_and_changes_nothing() {
    let line = "Another install or uninstall is running. Try again when it finishes.";
    let fake = Fake::failing(StartFailure::Busy(line.into()));
    let update = self_update(&fake);
    assert_eq!(update.begin(AskedBy::Web).await, Begin::Busy(line.into()));
    assert_eq!(update.current(), None);

    let fake = Fake::failing(StartFailure::Other("boom".into()));
    let update = self_update(&fake);
    update.inner.show(done());
    assert_eq!(
        update.begin(AskedBy::Web).await,
        Begin::Other("boom".into())
    );
    assert_eq!(update.current(), Some(done()));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        fake.reads().is_empty(),
        "nothing is polled after a failed start"
    );
}

#[tokio::test(start_paused = true)]
async fn the_file_is_read_every_second_until_it_holds_a_result() {
    let fake = Fake::new(vec![
        Some(UpdateResult::INSTALLING),
        Some(UpdateResult::INSTALLING),
        Some(done()),
    ]);
    let update = self_update(&fake);
    let begun = Instant::now();
    assert_eq!(update.begin(AskedBy::Web).await, Begin::Started);
    assert_eq!(ended(&update).await, Some(done()));
    tokio::time::sleep(Duration::from_secs(5)).await;
    let after: Vec<u64> = fake
        .reads()
        .iter()
        .map(|t| t.duration_since(begun).as_secs())
        .collect();
    assert_eq!(after, vec![1, 2, 3]);
    assert_eq!(update.current(), Some(done()));
    assert_eq!(fake.clears(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_file_missing_twice_is_an_update_without_a_result() {
    let fake = Fake::new(vec![None, None]);
    let update = self_update(&fake);
    update.begin(AskedBy::Web).await;
    assert_eq!(
        ended(&update).await,
        Some(UpdateResult::failed(ENDED_WITHOUT_RESULT))
    );
    assert_eq!(fake.reads().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_file_missing_once_is_read_again() {
    let fake = Fake::new(vec![
        None,
        Some(UpdateResult::INSTALLING),
        None,
        Some(done()),
    ]);
    let update = self_update(&fake);
    update.begin(AskedBy::Web).await;
    assert_eq!(ended(&update).await, Some(done()));
}

#[tokio::test(start_paused = true)]
async fn the_takeover_keeps_a_result_and_deletes_its_file() {
    let fake = Fake::new(vec![Some(done())]);
    let update = self_update(&fake);
    update.take_over().await;
    assert_eq!(update.current(), Some(done()));
    assert_eq!(fake.clears(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_takeover_follows_an_update_still_running() {
    let failed = UpdateResult::Failed {
        step: Some("download".into()),
        message: "Update failed at download: no network".into(),
        log: Some("/tmp/core.log".into()),
        kept: Some("0.8.0".into()),
        rollback_failed: false,
    };
    let fake = Fake::new(vec![Some(UpdateResult::INSTALLING), Some(failed.clone())]);
    let update = self_update(&fake);
    update.take_over().await;
    assert_eq!(update.current(), Some(UpdateResult::INSTALLING));
    assert_eq!(fake.clears(), 0);
    assert_eq!(ended(&update).await, Some(failed));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fake.clears(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_takeover_without_a_file_keeps_nothing() {
    let fake = Fake::new(vec![None]);
    let update = self_update(&fake);
    update.take_over().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(update.current(), None);
    assert_eq!(fake.clears(), 0);
    assert_eq!(fake.reads().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_result_is_kept_until_the_next_begin() {
    let fake = Fake::new(vec![Some(done()), Some(UpdateResult::INSTALLING)]);
    let update = self_update(&fake);
    update.take_over().await;
    assert_eq!(update.current(), Some(done()));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(update.current(), Some(done()));
    assert_eq!(update.begin(AskedBy::Web).await, Begin::Started);
    assert_eq!(update.current(), Some(UpdateResult::PREPARING));
}

#[tokio::test(start_paused = true)]
async fn taken_over_waits_for_the_first_read_whatever_it_found() {
    for (found, kept) in [(None, None), (Some(done()), Some(done()))] {
        let fake = Fake::new(vec![found]);
        let update = Arc::new(self_update(&fake));
        let waiting = {
            let update = update.clone();
            tokio::spawn(async move { update.taken_over().await })
        };
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!waiting.is_finished(), "nothing was read yet");
        update.take_over().await;
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .expect("taken_over did not end")
            .unwrap();
        assert_eq!(update.current(), kept);
    }
}

#[tokio::test(start_paused = true)]
async fn the_takeover_after_a_begin_leaves_the_update_alone() {
    let fake = Fake::new(vec![Some(UpdateResult::INSTALLING)]);
    let update = self_update(&fake);
    update.begin(AskedBy::Web).await;
    update.take_over().await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(fake.reads().len(), 2);
}

fn wait(held_by: Option<&str>, sessions: &[&str]) -> UpdateResult {
    UpdateResult::Waiting(Wait {
        to: "0.9.0".to_string(),
        held_by: held_by.map(str::to_string),
        sessions: sessions.iter().map(|id| working(id)).collect(),
    })
}

#[test]
fn every_state_as_json() {
    let cases = [
        (
            UpdateResult::PREPARING,
            r#"{"status":"running","phase":"preparing"}"#,
        ),
        (
            wait(None, &["01A"]),
            r#"{"status":"waiting","to":"0.9.0","for":null,"sessions":[{"id":"01A","title":"title of 01A","agent":"Work","needsYou":false,"turn":true,"background":0}]}"#,
        ),
        (
            wait(Some("01J"), &[]),
            r#"{"status":"waiting","to":"0.9.0","for":"01J","sessions":[]}"#,
        ),
        (
            UpdateResult::INSTALLING,
            r#"{"status":"running","phase":"installing"}"#,
        ),
        (UpdateResult::Canceled, r#"{"status":"canceled"}"#),
        (
            UpdateResult::Done {
                from: None,
                to: "0.9.0".into(),
            },
            r#"{"status":"done","from":null,"to":"0.9.0"}"#,
        ),
        (
            UpdateResult::UpToDate {
                version: "0.9.0".into(),
            },
            r#"{"status":"up_to_date","version":"0.9.0"}"#,
        ),
        (
            UpdateResult::failed("Could not check for a new version: x"),
            r#"{"status":"failed","step":null,"message":"Could not check for a new version: x","log":null,"kept":null,"rollbackFailed":false}"#,
        ),
    ];
    for (result, json) in cases {
        assert_eq!(serde_json::to_string(&result).unwrap(), json);
        assert_eq!(serde_json::from_str::<UpdateResult>(json).unwrap(), result);
    }
    let of_an_older_hub = serde_json::from_str::<UpdateResult>(r#"{"status":"running"}"#);
    assert_eq!(of_an_older_hub.unwrap(), UpdateResult::INSTALLING);
}

#[tokio::test(start_paused = true)]
async fn a_begin_right_after_a_result_waits_for_its_file_to_go() {
    let fake = Fake::new(vec![Some(UpdateResult::INSTALLING), Some(done())]);
    let update = self_update(&fake);
    update.begin(AskedBy::Web).await;
    assert_eq!(ended(&update).await, Some(done()));
    assert_eq!(update.begin(AskedBy::Web).await, Begin::Started);
    assert_eq!(
        *fake.calls.lock().unwrap(),
        vec!["prepare", "clear", "prepare"]
    );
}

struct Waiting {
    updater: Arc<FakeUpdater>,
    sessions: Arc<FakeSessions>,
    update: SelfUpdate,
    changes: broadcast::Receiver<Change>,
}

const READY: &str = "0.9.0";

impl Waiting {
    fn new(working: &[&str]) -> Waiting {
        let updater: Arc<FakeUpdater> = Arc::default();
        let sessions: Arc<FakeSessions> = Arc::default();
        sessions.set_working(working);
        let update = SelfUpdate::new(updater.clone(), Arc::new(Alone));
        update.set_sessions(sessions.clone());
        let changes = update.changes();
        Waiting {
            updater,
            sessions,
            update,
            changes,
        }
    }

    async fn begin(&self) {
        assert_eq!(self.update.begin(AskedBy::Web).await, Begin::Started);
    }

    async fn next(&mut self) -> UpdateResult {
        let change = tokio::time::timeout(Duration::from_secs(60), self.changes.recv()).await;
        change.expect("no change came").unwrap().update
    }

    async fn no_more(&mut self) {
        let change = tokio::time::timeout(Duration::from_secs(60), self.changes.recv()).await;
        assert!(change.is_err(), "{change:?}");
    }
}

fn install_failure() -> UpdateResult {
    UpdateResult::Failed {
        step: Some("verify".into()),
        message: "Checksum mismatch".into(),
        log: None,
        kept: None,
        rollback_failed: false,
    }
}

#[tokio::test(start_paused = true)]
async fn it_waits_for_the_agents() {
    let mut w = Waiting::new(&["01A", "01B"]);
    w.updater.set_ready(READY, vec![Some(done())]);
    w.begin().await;
    assert_eq!(w.next().await, UpdateResult::PREPARING);
    assert_eq!(w.next().await, wait(None, &["01A", "01B"]));
    assert_eq!(w.sessions.asked(), 1);
    w.sessions.stops("01A");
    assert_eq!(w.next().await, wait(None, &["01B"]));
    w.no_more().await;
    assert_eq!(w.updater.installs(), 0);
    w.sessions.stops("01B");
    assert_eq!(w.next().await, UpdateResult::INSTALLING);
    assert_eq!(w.next().await, done());
    w.no_more().await;
    assert_eq!(
        w.updater.asked(),
        [
            Asked::Prepare(AskedBy::Web),
            Asked::Install(READY.to_string(), AskedBy::Web),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn nobody_to_wait_for() {
    let mut w = Waiting::new(&[]);
    w.updater.set_ready(READY, vec![Some(done())]);
    w.begin().await;
    assert_eq!(w.next().await, UpdateResult::PREPARING);
    assert_eq!(w.next().await, UpdateResult::INSTALLING);
    assert_eq!(w.next().await, done());
}

#[tokio::test(start_paused = true)]
async fn a_failed_download_asks_nobody() {
    let up_to_date = UpdateResult::UpToDate {
        version: READY.to_string(),
    };
    let of_another_step = |step: &str| UpdateResult::Failed {
        step: Some(step.to_string()),
        message: "boom".to_string(),
        log: None,
        kept: None,
        rollback_failed: false,
    };
    let cut_off = Some(Progress {
        by: AskedBy::Web,
        stage: Stage::PreparingCutOff,
    });
    for (written, ended) in [
        (
            Some(of_another_step("download").into()),
            of_another_step("download"),
        ),
        (
            Some(of_another_step("verify").into()),
            of_another_step("verify"),
        ),
        (Some(up_to_date.clone().into()), up_to_date),
        (cut_off, UpdateResult::failed(ENDED_WITHOUT_RESULT)),
    ] {
        let mut w = Waiting::new(&["01A"]);
        w.updater.set_progress(vec![written]);
        w.begin().await;
        assert_eq!(w.next().await, UpdateResult::PREPARING);
        assert_eq!(w.next().await, ended);
        w.no_more().await;
        assert_eq!((w.sessions.asked(), w.updater.installs()), (0, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn they_go_on_when_nothing_was_installed() {
    let busy = "Another install or uninstall is running. Try again when it finishes.";
    for (not_started, ended) in [
        (None, install_failure()),
        (
            Some(StartFailure::Busy(busy.to_string())),
            UpdateResult::failed(busy),
        ),
    ] {
        let mut w = Waiting::new(&["01A"]);
        w.updater.set_ready(READY, vec![Some(install_failure())]);
        w.updater.set_install(not_started);
        w.begin().await;
        while w.next().await != wait(None, &["01A"]) {}
        w.sessions.stops("01A");
        assert_eq!(w.next().await, UpdateResult::INSTALLING);
        assert_eq!(w.next().await, ended);
        assert_eq!(w.sessions.went_on(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_wait_ends_with_its_hub() {
    let to = READY.to_string();
    for stage in [
        Stage::Preparing,
        Stage::PreparingCutOff,
        Stage::Ready { to },
    ] {
        let mut w = Waiting::new(&["01A"]);
        let by = AskedBy::Web;
        w.updater.set_progress(vec![Some(Progress { by, stage })]);
        w.update.take_over().await;
        assert_eq!(w.update.current(), None);
        assert_eq!(w.updater.clears(), 1);
        assert_eq!(w.updater.asked(), [Asked::Discard]);
        w.no_more().await;
    }
    let w = Waiting::new(&["01A"]);
    w.update.take_over().await;
    assert_eq!(w.update.current(), None);
    assert_eq!(w.updater.asked(), [Asked::Discard]);
}

impl Waiting {
    async fn begun(working: &[&str]) -> Waiting {
        let mut w = Waiting::new(working);
        w.updater.set_ready(READY, vec![Some(done())]);
        w.begin().await;
        while w.next().await != wait(None, working) {}
        w
    }
}

const RACES: usize = 200;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_one_counts() {
    let mut races = tokio::task::JoinSet::new();
    for race in 0..RACES {
        races.spawn(async move {
            let w = Waiting::begun(&["01A"]).await;
            let w = Arc::new(w);
            let other = w.clone();
            let other = tokio::spawn(async move {
                if race % 2 == 0 {
                    other.sessions.stops("01A");
                    None
                } else {
                    Some(other.update.press(Button::Now).is_ok())
                }
            });
            let is_canceled = w.update.press(Button::Cancel).is_ok();
            let is_now = other.await.unwrap();
            assert_ne!(is_now, Some(is_canceled));
            let ended = w.update.ended().await;
            let run = w.update.run.lock().await.take().unwrap();
            run.await.unwrap();
            let expected = if is_canceled {
                UpdateResult::Canceled
            } else {
                done()
            };
            assert_eq!(ended, Some(expected));
            assert_eq!(w.updater.installs(), usize::from(!is_canceled));
            assert_eq!(w.updater.discards(), usize::from(is_canceled));
            assert_eq!(w.sessions.went_on(), 1);
            for button in [Button::Now, Button::Cancel] {
                assert_eq!(w.update.press(button), Err(NotPressed::NotWaiting));
            }
        });
    }
    while let Some(race) = races.join_next().await {
        race.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_after_a_cancel_waits_until_its_download_is_gone() {
    let w = Waiting::begun(&["01A"]).await;
    w.update.press(Button::Cancel).unwrap();
    w.begin().await;
    let web = AskedBy::Web;
    let asked = [Asked::Prepare(web), Asked::Discard, Asked::Prepare(web)];
    assert_eq!(w.updater.asked(), asked);
}

#[tokio::test(start_paused = true)]
async fn sessions_that_end_with_the_hub_start_no_install() {
    let mut w = Waiting::new(&["01A"]);
    w.updater.set_ready(READY, vec![Some(done())]);
    w.begin().await;
    while w.next().await != wait(None, &["01A"]) {}
    w.update.hub_stops();
    w.sessions.stops("01A");
    w.no_more().await;
    assert_eq!(w.updater.installs(), 0);
}
