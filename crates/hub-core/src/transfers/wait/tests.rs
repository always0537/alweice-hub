use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::time::Instant;

use super::*;

const T: &str = "01JF0000000000000000000000";

/// Machines whose state the test sets: each ask answers the next error, then a client.
pub(crate) struct FakeLinks {
    pub answers: Mutex<Vec<LinkError>>,
    pub asked: Mutex<Vec<Instant>>,
}

impl FakeLinks {
    pub(crate) fn new(answers: Vec<LinkError>) -> Arc<FakeLinks> {
        Arc::new(FakeLinks {
            answers: Mutex::new(answers),
            asked: Mutex::default(),
        })
    }
}

#[async_trait]
impl Links for FakeLinks {
    async fn client(&self, _m: &MachineId) -> Result<TransferClient, LinkError> {
        self.asked.lock().unwrap().push(Instant::now());
        let mut answers = self.answers.lock().unwrap();
        if answers.is_empty() {
            return Ok(TransferClient::for_test("http://127.0.0.1:1"));
        }
        Err(answers.remove(0))
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    db: Db,
    changes: Arc<AtomicUsize>,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(crate::store::open(dir.path()).unwrap());
    db.call(|c| {
        c.execute(
            "INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count, state,
                                    files, done_files, bytes, done_bytes, failed, seq, at)
             VALUES (?1, 'copy', 'local', 'm1', '/in', 'x', 1, 'waiting', 1, 0, 1, 0, 0, 0, 1)",
            [T],
        )
    })
    .await
    .unwrap();
    Setup {
        _dir: dir,
        db,
        changes: Arc::default(),
    }
}

impl Setup {
    fn waiter(&self, links: Arc<FakeLinks>) -> Waiter {
        let changes = self.changes.clone();
        Waiter::new(
            self.db.clone(),
            links,
            Arc::new(move |t: &TransferId| {
                assert_eq!(t, T);
                changes.fetch_add(1, Ordering::SeqCst);
            }),
        )
    }

    async fn wait_column(&self) -> Option<Value> {
        let raw: Option<String> = self
            .db
            .call(|c| c.query_row("SELECT wait FROM transfers", [], |r| r.get(0)))
            .await
            .unwrap();
        raw.map(|w| serde_json::from_str(&w).unwrap())
    }
}

fn m1() -> MachineId {
    "m1".to_string()
}

#[tokio::test(start_paused = true)]
async fn it_asks_every_5_seconds_and_writes_each_new_reason() {
    let s = setup().await;
    let links = FakeLinks::new(vec![
        LinkError::MachineOffline,
        LinkError::MachineOffline,
        LinkError::Updating,
        LinkError::Incompatible {
            need: "1.2.3".into(),
            older: "local".into(),
        },
    ]);
    let waiter = s.waiter(links.clone());
    let start = Instant::now();
    let got = waiter
        .until_usable(&T.to_string(), &m1(), &CancellationToken::new())
        .await;
    assert!(got.is_ok());
    let asked: Vec<u64> = links
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|at| at.duration_since(start).as_secs())
        .collect();
    assert_eq!(asked, vec![5, 10, 15, 20, 25]);
    // offline, updating, incompatible: the second offline changed nothing.
    assert_eq!(s.changes.load(Ordering::SeqCst), 3);
    assert_eq!(
        s.wait_column().await,
        Some(json!({"machine": "local", "why": "incompatible", "need": "1.2.3"}))
    );
}

#[tokio::test(start_paused = true)]
async fn a_reason_already_written_is_not_written_again() {
    let s = setup().await;
    let offline = reason(&m1(), &LinkError::MachineOffline);
    assert_eq!(
        offline,
        json!({"machine": "m1", "why": "offline", "need": null})
    );
    let text = offline.to_string();
    s.db.call(move |c| c.execute("UPDATE transfers SET wait = ?1", [text]))
        .await
        .unwrap();
    let waiter = s.waiter(FakeLinks::new(vec![LinkError::MachineOffline]));
    waiter
        .until_usable(&T.to_string(), &m1(), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(s.changes.load(Ordering::SeqCst), 0);
    assert_eq!(
        reason(&m1(), &LinkError::Tunnel("x".into()))["why"],
        json!("link")
    );
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_transfer_stops_waiting() {
    let s = setup().await;
    let waiter = s.waiter(FakeLinks::new(vec![LinkError::MachineOffline; 1000]));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(12)).await;
        stop.cancel();
    });
    let got = waiter.until_usable(&T.to_string(), &m1(), &cancel).await;
    assert_eq!(got.unwrap_err(), Cancelled);
}

#[tokio::test(start_paused = true)]
async fn after_breaks_it_waits_a_minute_though_the_machine_is_well() {
    let s = setup().await;
    let links = FakeLinks::new(Vec::new());
    let waiter = s.waiter(links.clone());
    let start = Instant::now();
    waiter
        .until_usable_after_breaks(&T.to_string(), &m1(), &CancellationToken::new(), start)
        .await
        .unwrap();
    assert!(start.elapsed() >= AFTER_BREAKS);
    let asked = links.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].duration_since(start) >= AFTER_BREAKS);
    assert_eq!(
        s.wait_column().await,
        Some(json!({"machine": "m1", "why": "link", "need": null}))
    );
    assert_eq!(s.changes.load(Ordering::SeqCst), 1);
}
