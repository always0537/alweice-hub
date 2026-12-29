use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tokio::task::JoinHandle;

use super::*;

const T: &str = "01JF0000000000000000000000";
const HOUR: u64 = 3600;

/// A machine whose state the test sets; it notes when it was connected and when its link was
/// asked for.
struct FakeProbe {
    why: Mutex<Option<Why>>,
    /// Whether its data link opens.
    link: AtomicBool,
    /// Whether a connection hangs until the wait ends.
    hang: AtomicBool,
    connects: Mutex<Vec<Instant>>,
    opens: Mutex<Vec<Instant>>,
}

impl FakeProbe {
    fn new(why: Option<Why>, link: bool) -> Arc<FakeProbe> {
        Arc::new(FakeProbe {
            why: Mutex::new(why),
            link: AtomicBool::new(link),
            hang: AtomicBool::new(false),
            connects: Mutex::default(),
            opens: Mutex::default(),
        })
    }

    fn set(&self, why: Option<Why>, link: bool) {
        *self.why.lock().unwrap() = why;
        self.link.store(link, Ordering::SeqCst);
    }

    fn connects(&self, from: Instant) -> Vec<u64> {
        secs(&self.connects, from)
    }

    fn opens(&self, from: Instant) -> Vec<u64> {
        secs(&self.opens, from)
    }
}

fn secs(at: &Mutex<Vec<Instant>>, from: Instant) -> Vec<u64> {
    at.lock()
        .unwrap()
        .iter()
        .map(|a| a.duration_since(from).as_secs())
        .collect()
}

#[async_trait]
impl Links for FakeProbe {
    async fn client(&self, _m: &MachineId) -> Result<TransferClient, LinkError> {
        self.opens.lock().unwrap().push(Instant::now());
        if self.link.load(Ordering::SeqCst) {
            Ok(TransferClient::for_test("http://127.0.0.1:1"))
        } else {
            Err(LinkError::Tunnel("refused".into()))
        }
    }
}

#[async_trait]
impl Probe for FakeProbe {
    async fn reason(&self, _m: &MachineId) -> Option<Why> {
        self.why.lock().unwrap().clone()
    }

    async fn connect(&self, _m: &MachineId) {
        self.connects.lock().unwrap().push(Instant::now());
        if self.hang.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    db: Db,
    changes: Arc<AtomicUsize>,
    stucks: Arc<AtomicUsize>,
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
        stucks: Arc::default(),
    }
}

impl Setup {
    fn waiter(&self, probe: Arc<FakeProbe>) -> Arc<Waiter> {
        let (changes, stucks) = (self.changes.clone(), self.stucks.clone());
        Arc::new(Waiter::new(
            self.db.clone(),
            probe,
            Arc::new(move |t: &TransferId| {
                assert_eq!(t, T);
                changes.fetch_add(1, Ordering::SeqCst);
            }),
            Arc::new(move |t: &TransferId| {
                assert_eq!(t, T);
                stucks.fetch_add(1, Ordering::SeqCst);
            }),
        ))
    }

    async fn wait_column(&self) -> Option<Value> {
        let raw: Option<String> = self
            .db
            .call(|c| c.query_row("SELECT wait FROM transfers", [], |r| r.get(0)))
            .await
            .unwrap();
        raw.map(|w| serde_json::from_str(&w).unwrap())
    }

    fn changes(&self) -> usize {
        self.changes.load(Ordering::SeqCst)
    }

    fn stucks(&self) -> usize {
        self.stucks.load(Ordering::SeqCst)
    }
}

type Waiting = JoinHandle<Result<TransferClient, Cancelled>>;

/// Waits for m1 in a task of its own; `since` as for a file that keeps breaking off.
fn wait(waiter: &Arc<Waiter>, cancel: &CancellationToken, since: Option<Instant>) -> Waiting {
    let (waiter, cancel) = (waiter.clone(), cancel.clone());
    tokio::spawn(async move {
        match since {
            None => waiter.until_usable(&T.to_string(), &m1(), &cancel).await,
            Some(s) => {
                waiter
                    .until_usable_after_breaks(&T.to_string(), &m1(), &cancel, s)
                    .await
            }
        }
    })
}

/// The wait ends with a client within `secs` seconds.
async fn ends_within(w: Waiting, secs: u64) {
    let got = tokio::time::timeout(Duration::from_secs(secs), w)
        .await
        .expect("still waiting")
        .unwrap();
    assert!(got.is_ok());
}

async fn sleep(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

fn m1() -> MachineId {
    "m1".to_string()
}

fn offline() -> Value {
    json!({"machine": "m1", "why": "offline", "need": null})
}

fn link() -> Value {
    json!({"machine": "m1", "why": "link", "need": null})
}

/// 0, 60, 120, … for `n` minutes, starting at `first`.
fn each_minute(first: u64, n: u64) -> Vec<u64> {
    (0..n).map(|i| first + i * 60).collect()
}

// ---- V1, V2 ----

#[tokio::test(start_paused = true)]
async fn an_offline_machine_is_connected_once_a_minute() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR - 2).await;
    assert_eq!(probe.connects(start), each_minute(0, 60));
    assert!(probe.opens(start).is_empty());
    assert_eq!(s.wait_column().await, Some(offline()));
    assert_eq!(s.changes(), 1);
    assert_eq!(s.stucks(), 0);
    w.abort();
}

#[tokio::test(start_paused = true)]
async fn after_an_hour_it_tells_once_and_stops_connecting_but_still_waits() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR + 2).await;
    assert_eq!(s.stucks(), 1);
    assert_eq!(probe.connects(start).len(), 60);
    sleep(2 * HOUR).await;
    assert_eq!(probe.connects(start).len(), 60);
    assert_eq!(s.stucks(), 1);
    // Connected by hand.
    probe.set(None, true);
    ends_within(w, 5).await;
    assert_eq!(s.stucks(), 1);
}

// ---- Two waits for one machine ----

#[tokio::test(start_paused = true)]
async fn a_machine_two_transfers_wait_for_is_connected_once_a_minute() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let first = wait(&waiter, &CancellationToken::new(), None);
    sleep(20).await;
    let second = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR - 22).await;
    assert_eq!(probe.connects(start), each_minute(0, 60));
    assert_eq!(s.stucks(), 0);
    sleep(4).await;
    assert_eq!(s.stucks(), 1, "the first at its hour");
    sleep(20).await;
    assert_eq!(s.stucks(), 2, "the second at its own");
    // The second still tries once its first stopped, until its own hour.
    assert_eq!(probe.connects(start), each_minute(0, 61));
    sleep(600).await;
    assert_eq!(probe.connects(start).len(), 61);
    first.abort();
    second.abort();
}

// ---- Detail 26: sign-in refused, host key changed ----

#[tokio::test(start_paused = true)]
async fn a_machine_connecting_again_cannot_mend_is_not_connected() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::OfflineUntilConnected), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR + 2).await;
    assert!(probe.connects(start).is_empty());
    assert_eq!(s.wait_column().await, Some(offline()));
    assert_eq!(s.stucks(), 1);
    // Connected by hand.
    probe.set(None, true);
    ends_within(w, 5).await;
    assert!(probe.connects(start).is_empty());
    assert_eq!(s.stucks(), 1);
}

#[test]
fn only_a_refused_sign_in_or_a_changed_host_key_is_not_connected_again() {
    use hub_machines::machines::Reason;
    for (reason, why) in [
        (Some(Reason::AuthFailed), Why::OfflineUntilConnected),
        (Some(Reason::HostKeyChanged), Why::OfflineUntilConnected),
        (Some(Reason::Unofficial), Why::OfflineUntilConnected),
        (Some(Reason::Disconnected), Why::Offline),
        (Some(Reason::Unreachable), Why::Offline),
        (Some(Reason::Timeout), Why::Offline),
        (Some(Reason::HostKeyUnknown), Why::Offline),
        (Some(Reason::HubMissing), Why::Offline),
        (Some(Reason::StartFailed), Why::Offline),
        (Some(Reason::SshMissing), Why::Offline),
        (None, Why::Offline),
    ] {
        assert_eq!(offline_for(reason), why, "{reason:?}");
    }
}

// ---- V3 ----

#[tokio::test(start_paused = true)]
async fn a_machine_back_goes_on_at_the_next_look() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(152).await;
    probe.set(None, true);
    ends_within(w, 5).await;
    assert_eq!(probe.connects(start), vec![0, 60, 120]);
    assert_eq!(probe.opens(start).len(), 1);
    // Only the reason; the engine writes the end of the wait.
    assert_eq!(s.changes(), 1);
    assert_eq!(s.wait_column().await, Some(offline()));
}

// ---- V4 ----

#[tokio::test(start_paused = true)]
async fn a_machine_that_updates_is_left_alone() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Updating), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR + 2).await;
    assert_eq!(
        s.wait_column().await,
        Some(json!({"machine": "m1", "why": "updating", "need": null}))
    );
    assert!(probe.connects(start).is_empty());
    assert!(probe.opens(start).is_empty());
    assert_eq!(s.stucks(), 1);
    probe.set(None, true);
    ends_within(w, 5).await;
    assert!(probe.connects(start).is_empty());
    assert_eq!(s.stucks(), 1);
}

// ---- V5 ----

#[tokio::test(start_paused = true)]
async fn an_incompatible_machine_is_left_alone_until_it_is_compatible() {
    let s = setup().await;
    let probe = FakeProbe::new(
        Some(Why::Incompatible {
            need: "0.11.0".into(),
            older: "m1".into(),
        }),
        false,
    );
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR + 2).await;
    assert_eq!(
        s.wait_column().await,
        Some(json!({"machine": "m1", "why": "incompatible", "need": "0.11.0"}))
    );
    assert!(probe.connects(start).is_empty());
    assert!(probe.opens(start).is_empty());
    assert_eq!(s.stucks(), 1);
    probe.set(None, true);
    ends_within(w, 5).await;
}

#[tokio::test(start_paused = true)]
async fn an_older_local_hub_is_named_with_the_version_it_needs() {
    let s = setup().await;
    let probe = FakeProbe::new(
        Some(Why::Incompatible {
            need: "0.12.0".into(),
            older: "local".into(),
        }),
        false,
    );
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let cancel = CancellationToken::new();
    let w = wait(&waiter, &cancel, None);
    sleep(12).await;
    assert_eq!(
        s.wait_column().await,
        Some(json!({"machine": "local", "why": "incompatible", "need": "0.12.0"}))
    );
    assert!(probe.connects(start).is_empty());
    cancel.cancel();
    assert_eq!(w.await.unwrap().unwrap_err(), Cancelled);
}

// ---- V6 ----

#[tokio::test(start_paused = true)]
async fn a_link_that_will_not_open_is_opened_again_once_a_minute() {
    let s = setup().await;
    let probe = FakeProbe::new(None, false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR + 2).await;
    assert_eq!(probe.opens(start), each_minute(5, 60));
    assert!(probe.connects(start).is_empty());
    assert_eq!(s.wait_column().await, Some(link()));
    assert_eq!(s.stucks(), 1);
    sleep(600).await;
    assert_eq!(probe.opens(start).len(), 60);
    // Offline, then connected by hand.
    probe.set(Some(Why::Offline), false);
    sleep(10).await;
    assert!(probe.connects(start).is_empty());
    probe.set(None, true);
    ends_within(w, 5).await;
    assert_eq!(probe.opens(start).len(), 61);
    assert_eq!(s.stucks(), 1);
}

// ---- V7 ----

#[tokio::test(start_paused = true)]
async fn a_new_reason_is_written_and_the_hour_still_counts_from_the_start() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(1802).await;
    assert_eq!(s.wait_column().await, Some(offline()));
    probe.set(Some(Why::Updating), false);
    sleep(HOUR - 1802 - 4).await;
    assert_eq!(
        s.wait_column().await,
        Some(json!({"machine": "m1", "why": "updating", "need": null}))
    );
    assert_eq!(s.stucks(), 0);
    sleep(6).await;
    assert_eq!(s.stucks(), 1);
    probe.set(None, true);
    ends_within(w, 5).await;
    // offline, updating: never null.
    assert_eq!(s.changes(), 2);
}

// ---- V8 ----

#[tokio::test(start_paused = true)]
async fn each_wait_has_an_hour_of_its_own() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(50 * 60).await;
    probe.set(None, true);
    ends_within(w, 5).await;
    probe.set(Some(Why::Offline), false);
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(HOUR - 2).await;
    assert_eq!(s.stucks(), 0);
    sleep(4).await;
    assert_eq!(s.stucks(), 1);
    w.abort();
}

// ---- V9 ----

#[tokio::test(start_paused = true)]
async fn a_cancelled_wait_ends_at_once_and_connects_no_more() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let start = Instant::now();
    let cancel = CancellationToken::new();
    let w = wait(&waiter, &cancel, None);
    sleep(62).await;
    cancel.cancel();
    let got = tokio::time::timeout(Duration::from_millis(1), w)
        .await
        .unwrap();
    assert_eq!(got.unwrap().unwrap_err(), Cancelled);
    sleep(600).await;
    assert_eq!(probe.connects(start), vec![0, 60]);
}

#[tokio::test(start_paused = true)]
async fn a_wait_cancelled_while_it_connects_ends_at_once() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    probe.hang.store(true, Ordering::SeqCst);
    let waiter = s.waiter(probe.clone());
    let cancel = CancellationToken::new();
    let w = wait(&waiter, &cancel, None);
    sleep(2).await;
    cancel.cancel();
    let got = tokio::time::timeout(Duration::from_millis(1), w)
        .await
        .unwrap();
    assert_eq!(got.unwrap().unwrap_err(), Cancelled);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_transfer_stops_waiting() {
    let s = setup().await;
    let waiter = s.waiter(FakeProbe::new(Some(Why::Offline), false));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(12)).await;
        stop.cancel();
    });
    let got = waiter.until_usable(&T.to_string(), &m1(), &cancel).await;
    assert_eq!(got.unwrap_err(), Cancelled);
}

// ---- V10 ----

#[tokio::test(start_paused = true)]
async fn nothing_is_connected_while_no_transfer_waits() {
    let s = setup().await;
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let start = Instant::now();
    let _waiter = s.waiter(probe.clone());
    sleep(2 * HOUR).await;
    assert!(probe.connects(start).is_empty());
    assert!(probe.opens(start).is_empty());
}

// ---- V10a ----

#[tokio::test(start_paused = true)]
async fn a_file_that_keeps_breaking_off_waits_a_minute_and_is_told_stuck_once() {
    let s = setup().await;
    let probe = FakeProbe::new(None, true);
    let waiter = s.waiter(probe.clone());
    let since = Instant::now();
    let w = wait(&waiter, &CancellationToken::new(), Some(since));
    sleep(1).await;
    assert_eq!(s.wait_column().await, Some(link()));
    ends_within(w, 61).await;
    assert_eq!(probe.opens(since), vec![60]);

    // The same file breaks off again, twice, ten minutes apart.
    for _ in 0..2 {
        sleep(600).await;
        let entered = Instant::now();
        let w = wait(&waiter, &CancellationToken::new(), Some(since));
        ends_within(w, 61).await;
        assert_eq!(*probe.opens(entered).last().unwrap(), 60);
    }
    assert_eq!(s.stucks(), 0);

    // Its link stays down until an hour since the first break.
    probe.set(None, false);
    let cancel = CancellationToken::new();
    let w = wait(&waiter, &cancel, Some(since));
    let left = HOUR - since.elapsed().as_secs();
    sleep(left - 2).await;
    assert_eq!(s.stucks(), 0);
    sleep(7).await;
    assert_eq!(s.stucks(), 1);
    cancel.cancel();
    assert_eq!(w.await.unwrap().unwrap_err(), Cancelled);

    // Back for the same break: not told again, and no more tries.
    let tried = probe.opens.lock().unwrap().len();
    let cancel = CancellationToken::new();
    let w = wait(&waiter, &cancel, Some(since));
    sleep(300).await;
    assert_eq!(s.stucks(), 1);
    assert_eq!(probe.opens.lock().unwrap().len(), tried);
    cancel.cancel();
    assert_eq!(w.await.unwrap().unwrap_err(), Cancelled);

    // A new break counts its own hour.
    let since = Instant::now();
    let cancel = CancellationToken::new();
    let w = wait(&waiter, &cancel, Some(since));
    sleep(HOUR - 2).await;
    assert_eq!(s.stucks(), 1);
    sleep(7).await;
    assert_eq!(s.stucks(), 2);
    cancel.cancel();
    assert_eq!(w.await.unwrap().unwrap_err(), Cancelled);
}

// ---- V13 ----

#[tokio::test(start_paused = true)]
async fn a_link_up_while_requests_fail_is_given_back_after_5_seconds() {
    let s = setup().await;
    let probe = FakeProbe::new(None, true);
    let waiter = s.waiter(probe.clone());
    for _ in 0..3 {
        let entered = Instant::now();
        waiter
            .until_usable(&T.to_string(), &m1(), &CancellationToken::new())
            .await
            .unwrap();
        assert!(entered.elapsed() >= ASK_EVERY);
    }
    assert_eq!(probe.opens.lock().unwrap().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_reason_already_written_is_not_written_again() {
    let s = setup().await;
    let offline_now = reason(&m1(), &LinkError::MachineOffline);
    assert_eq!(offline_now, offline());
    let text = offline_now.to_string();
    s.db.call(move |c| c.execute("UPDATE transfers SET wait = ?1", [text]))
        .await
        .unwrap();
    let probe = FakeProbe::new(Some(Why::Offline), false);
    let waiter = s.waiter(probe.clone());
    let w = wait(&waiter, &CancellationToken::new(), None);
    sleep(12).await;
    probe.set(None, true);
    ends_within(w, 5).await;
    assert_eq!(s.changes(), 0);
    assert_eq!(
        reason(&m1(), &LinkError::Tunnel("x".into()))["why"],
        json!("link")
    );
}
