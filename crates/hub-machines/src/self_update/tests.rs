use std::collections::VecDeque;
use std::sync::Mutex as StdMutex;

use tokio::time::Instant;

use super::*;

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

    fn start(&self) -> Result<(), StartFailure> {
        *self.starts.lock().unwrap() += 1;
        self.calls.lock().unwrap().push("start");
        self.start.lock().unwrap().clone()
    }

    fn prepare(&self, _: AskedBy) -> Result<(), StartFailure> {
        unreachable!()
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

fn done() -> UpdateResult {
    UpdateResult::Done {
        from: Some("0.8.0".into()),
        to: "0.9.0".into(),
    }
}

fn self_update(fake: &Arc<Fake>) -> SelfUpdate {
    SelfUpdate::new(fake.clone())
}

async fn ended(update: &SelfUpdate) -> Option<UpdateResult> {
    let mut rx = update.subscribe();
    tokio::time::timeout(Duration::from_secs(60), async {
        rx.wait_for(|s| !matches!(s, Some(UpdateResult::INSTALLING)))
            .await
            .unwrap()
            .clone()
    })
    .await
    .expect("the update never ended")
}

#[test]
fn an_update_in_two_steps_looks_like_one_that_runs() {
    let ready = Stage::Ready { to: "0.9.0".into() };
    for (stage, shown) in [
        (Stage::Preparing, UpdateResult::PREPARING),
        (ready, UpdateResult::PREPARING),
        (Stage::Installing, UpdateResult::INSTALLING),
        (Stage::Ended(done()), done()),
    ] {
        let by = AskedBy::Web;
        assert_eq!(Progress { by, stage }.shown(), shown);
    }
}

#[tokio::test(start_paused = true)]
async fn begin_starts_once_and_says_running_the_second_time() {
    let fake = Fake::new(vec![Some(UpdateResult::INSTALLING)]);
    let update = self_update(&fake);
    assert_eq!(update.begin().await, Begin::Started);
    assert_eq!(update.current(), Some(UpdateResult::INSTALLING));
    assert_eq!(update.begin().await, Begin::Running);
    assert_eq!(fake.starts(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_start_says_why_and_changes_nothing() {
    let line = "Another install or uninstall is running. Try again when it finishes.";
    let fake = Fake::failing(StartFailure::Busy(line.into()));
    let update = self_update(&fake);
    assert_eq!(update.begin().await, Begin::Busy(line.into()));
    assert_eq!(update.current(), None);

    let fake = Fake::failing(StartFailure::Other("boom".into()));
    let update = self_update(&fake);
    update.inner.state.send_replace(Some(done()));
    assert_eq!(update.begin().await, Begin::Other("boom".into()));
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
    assert_eq!(update.begin().await, Begin::Started);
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
    update.begin().await;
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
    update.begin().await;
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
    assert_eq!(update.begin().await, Begin::Started);
    assert_eq!(update.current(), Some(UpdateResult::INSTALLING));
}

#[tokio::test(start_paused = true)]
async fn a_subscriber_sees_running_then_the_result() {
    let fake = Fake::new(vec![Some(UpdateResult::INSTALLING), Some(done())]);
    let update = self_update(&fake);
    let mut rx = update.subscribe();
    let watcher = tokio::spawn(async move {
        let mut seen = Vec::new();
        while rx.changed().await.is_ok() {
            let state = rx.borrow_and_update().clone();
            let last = !matches!(state, Some(UpdateResult::INSTALLING));
            seen.push(state);
            if last {
                break;
            }
        }
        seen
    });
    update.begin().await;
    let seen = tokio::time::timeout(Duration::from_secs(60), watcher)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seen, vec![Some(UpdateResult::INSTALLING), Some(done())]);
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
    update.begin().await;
    update.take_over().await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(fake.reads().len(), 2);
}

fn working(id: &str) -> StillWorking {
    StillWorking {
        id: id.to_string(),
        title: "Fix login".to_string(),
        agent: "Work".to_string(),
        needs_you: true,
        turn: true,
        background: 0,
    }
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
            r#"{"status":"waiting","to":"0.9.0","for":null,"sessions":[{"id":"01A","title":"Fix login","agent":"Work","needsYou":true,"turn":true,"background":0}]}"#,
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
    update.begin().await;
    assert_eq!(ended(&update).await, Some(done()));
    assert_eq!(update.begin().await, Begin::Started);
    assert_eq!(*fake.calls.lock().unwrap(), vec!["start", "clear", "start"]);
}
