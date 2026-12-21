use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::{Notify, Semaphore};

use super::*;
use crate::clock::ManualClock;
use crate::files::list::Kind;
use crate::files::manage::conflicts::Conflict;
use crate::files::transfer::TransferKind;
use crate::files::transfer::source::Top;
use crate::machines::datalink::LinkError;
use crate::transfers::fake::{Act, Fake, FakeSides};
use crate::transfers::plan::{Planned, Ready};
use crate::transfers::run::side::SideError;

const NOW: i64 = 1_800_000_000;
const MTIME: i64 = 1000;

/// Transfer ids, in the order they are queued.
const A: &str = "01JF000000000000000000000A";
const B: &str = "01JF000000000000000000000B";
const C: &str = "01JF000000000000000000000C";

struct Rig {
    _dir: tempfile::TempDir,
    db: Db,
    fake: Arc<Fake>,
    transfers: Transfers,
    clock: Arc<ManualClock>,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(crate::store::open(dir.path()).unwrap());
    let fake = Fake::new();
    let clock = Arc::new(ManualClock::new(NOW));
    let sides: Arc<dyn Sides> = Arc::new(FakeSides(fake.clone()));
    let runner = Runner::new(db.clone(), sides.clone(), clock.clone());
    let transfers = Transfers::new(
        db.clone(),
        sides,
        runner,
        clock.clone(),
        Log::new(dir.path()),
    );
    Rig {
        _dir: dir,
        db,
        fake,
        transfers,
        clock,
    }
}

/// The file of transfer `t` at X.
fn src(t: &str) -> String {
    format!("/x/{t}/f")
}

impl Rig {
    /// Transfer `t` of one folder holding one small file, from this machine to `to`, written
    /// `queued` at `seq`.
    async fn add(&self, t: &str, seq: i64, to: &str) {
        self.fake.add_x(&src(t), b"hello".to_vec(), MTIME);
        let (id, to) = (t.to_string(), to.to_string());
        self.db
            .call(move |c| {
                c.execute(
                    "INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count,
                                            state, files, done_files, bytes, done_bytes, failed,
                                            seq, at)
                     VALUES (?1, 'copy', 'local', ?2, '/y/in', ?1, 1, 'queued', 1, 0, 5, 0, 0,
                             ?3, 1)",
                    rusqlite::params![id, to, seq],
                )?;
                let top = format!("/x/{id}");
                c.execute(
                    "INSERT INTO transfer_items (transfer, seq, top, rel, kind, dest_rel, answer,
                                                 state, trash)
                     VALUES (?1, 0, ?2, '', 'dir', ?1, 'fail', 'todo', 1)",
                    rusqlite::params![id, top],
                )?;
                c.execute(
                    "INSERT INTO transfer_items (transfer, seq, top, rel, kind, size, mtime,
                                                 dest_rel, answer, state)
                     VALUES (?1, 1, ?2, 'f', 'file', 5, ?3, ?4, 'fail', 'todo')",
                    rusqlite::params![id, top, MTIME, format!("{id}/f")],
                )?;
                Ok(())
            })
            .await
            .unwrap();
    }

    async fn state(&self, t: &str) -> String {
        let t = t.to_string();
        self.db
            .call(move |c| {
                c.query_row("SELECT state FROM transfers WHERE id = ?1", [t], |r| {
                    r.get(0)
                })
            })
            .await
            .unwrap()
    }

    async fn seq(&self, t: &str) -> i64 {
        let t = t.to_string();
        self.db
            .call(move |c| {
                c.query_row("SELECT seq FROM transfers WHERE id = ?1", [t], |r| r.get(0))
            })
            .await
            .unwrap()
    }

    async fn phase(&self, t: &str) -> Option<Phase> {
        self.transfers
            .0
            .queue
            .lock()
            .await
            .engines
            .get(t)
            .map(|e| e.phase)
    }

    /// Waits (in the paused time) until transfer `t` is in `state`.
    async fn until(&self, t: &str, state: &str) {
        for _ in 0..600 {
            if self.state(t).await == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{t} never got {state}: it is {}", self.state(t).await);
    }

    /// Lets every task run for `secs` of the paused time.
    async fn idle(&self, secs: u64) {
        tokio::time::sleep(Duration::from_secs(secs)).await;
    }

    /// The reads of transfer `t`'s file so far.
    fn reads(&self, t: &str) -> usize {
        let read = format!("read {}@0", src(t));
        self.fake.calls().iter().filter(|c| **c == read).count()
    }
}

/// Reads of `t`'s file wait for a permit of the semaphore answered.
fn hold_reads(fake: &Fake, t: &str) -> Arc<Semaphore> {
    let sem = Arc::new(Semaphore::new(0));
    let (read, held) = (format!("read {}@0", src(t)), sem.clone());
    fake.hook(move |call| (call == read).then(|| Act::Hold(held.clone())));
    sem
}

/// Machine `m` cannot be used while `down` holds; reads of `t`'s file wait for the permit.
fn down_and_held(fake: &Fake, m: &str, down: Arc<AtomicBool>, t: &str) -> Arc<Semaphore> {
    let sem = Arc::new(Semaphore::new(0));
    let (side, read, held) = (
        format!("side {m}"),
        format!("read {}@0", src(t)),
        sem.clone(),
    );
    fake.hook(move |call| {
        if call == side && down.load(Ordering::SeqCst) {
            return Some(Act::Fail(SideError::Machine(LinkError::MachineOffline)));
        }
        (call == read).then(|| Act::Hold(held.clone()))
    });
    sem
}

fn gate(fake: &Fake) -> Arc<Notify> {
    let gate = Arc::new(Notify::new());
    *fake.wait_gate.lock().unwrap() = Some(gate.clone());
    gate
}

fn ends(rx: &mut broadcast::Receiver<TransferNotice>) -> Vec<(String, EndState)> {
    let mut seen = Vec::new();
    while let Ok(n) = rx.try_recv() {
        if let TransferNotice::Ended { id, state, .. } = n {
            seen.push((id, state));
        }
    }
    seen
}

// ---- V9 ----

#[tokio::test(start_paused = true)]
async fn one_runs_at_a_time_and_a_waiting_one_lets_the_next_run() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let held = down_and_held(&r.fake, "m2", down.clone(), B);
    let gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.add(B, 1, "m1").await;
    r.add(C, 5, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "waiting").await;
    r.until(B, "running").await;
    assert_eq!(r.state(C).await, "queued");
    assert_eq!(r.phase(A).await, Some(Phase::Waiting));

    // A's machine is back while B runs: A waits for its turn before C.
    down.store(false, Ordering::SeqCst);
    gate.notify_one();
    r.until(A, "queued").await;
    r.idle(3).await;
    assert_eq!(r.phase(A).await, Some(Phase::Resumed));
    assert_eq!(r.state(A).await, "queued");
    assert_eq!(r.seq(A).await, 4);
    assert_eq!(r.state(C).await, "queued");

    held.add_permits(10);
    r.until(C, "done").await;
    assert_eq!(
        ends(&mut notices),
        [
            (B.to_string(), EndState::Done),
            (A.to_string(), EndState::Done),
            (C.to_string(), EndState::Done),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn one_back_from_waiting_with_nothing_running_goes_on_at_once() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let _held = down_and_held(&r.fake, "m2", down.clone(), B);
    let gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "waiting").await;
    down.store(false, Ordering::SeqCst);
    gate.notify_one();
    r.until(A, "done").await;
    assert_eq!(r.seq(A).await, 0);
}

// ---- V18 ----

#[tokio::test(start_paused = true)]
async fn a_queued_transfer_with_an_engine_is_not_started_again() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let _held = down_and_held(&r.fake, "m2", down.clone(), C);
    let _gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "waiting").await;
    // As the engine writes it once its machine is back, before it says so.
    let id = A.to_string();
    r.db.call(move |c| c.execute("UPDATE transfers SET state = 'queued' WHERE id = ?1", [id]))
        .await
        .unwrap();
    r.add(C, 1, "m1").await;
    r.transfers.enqueue(&C.to_string()).await;
    r.until(C, "running").await;
    r.idle(2).await;
    assert_eq!(r.state(A).await, "queued");
    assert_eq!(r.phase(A).await, Some(Phase::Waiting));
}

#[tokio::test(start_paused = true)]
async fn an_engine_that_stops_without_an_end_leaves_its_row_and_the_next_runs() {
    let r = rig();
    // Not a ULID: its engine stops before it starts.
    r.add("bad", 0, "m1").await;
    r.add(B, 1, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&B.to_string()).await;
    r.until(B, "done").await;
    r.idle(2).await;
    assert_eq!(r.state("bad").await, "queued");
    assert!(r.phase("bad").await.is_none());
    assert_eq!(ends(&mut notices), [(B.to_string(), EndState::Done)]);
}

#[tokio::test(start_paused = true)]
async fn cancelling_one_back_from_waiting_waits_for_its_end() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let held = down_and_held(&r.fake, "m2", down.clone(), B);
    let gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.add(B, 1, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(B, "running").await;
    down.store(false, Ordering::SeqCst);
    gate.notify_one();
    r.until(A, "queued").await;
    r.idle(1).await;
    assert_eq!(r.phase(A).await, Some(Phase::Resumed));
    let got = r.transfers.cancel(A).await.unwrap();
    assert_eq!(got["transfer"]["state"], "cancelled");
    assert!(r.phase(A).await.is_none());
    assert_eq!(ends(&mut notices), [(A.to_string(), EndState::Cancelled)]);
    held.add_permits(10);
    r.until(B, "done").await;
}

// ---- V10 ----

#[tokio::test(start_paused = true)]
async fn a_queued_transfer_is_cancelled_at_once_and_never_starts() {
    let r = rig();
    let held = hold_reads(&r.fake, A);
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "running").await;
    r.clock.advance(7);
    let got = r.transfers.cancel(B).await.unwrap();
    assert_eq!(got["transfer"]["state"], "cancelled");
    assert_eq!(got["transfer"]["ended"], (NOW + 7) * 1000);
    assert_eq!(ends(&mut notices), [(B.to_string(), EndState::Cancelled)]);
    held.add_permits(10);
    r.until(A, "done").await;
    r.idle(2).await;
    assert_eq!(r.state(B).await, "cancelled");
    assert_eq!(r.reads(B), 0);
}

#[tokio::test(start_paused = true)]
async fn a_running_transfer_answers_once_it_stopped() {
    let r = rig();
    let _held = hold_reads(&r.fake, A);
    r.add(A, 0, "m1").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "running").await;
    let got = r.transfers.cancel(A).await.unwrap();
    assert_eq!(got["transfer"]["state"], "cancelled");
    assert!(got["transfer"]["ended"].is_i64());
    // One that ended stays as it is.
    let again = r.transfers.cancel(A).await.unwrap();
    assert_eq!(again, got);
}

#[tokio::test(start_paused = true)]
async fn a_waiting_transfer_is_cancelled() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let _held = down_and_held(&r.fake, "m2", down, B);
    let _gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "waiting").await;
    let got = r.transfers.cancel(A).await.unwrap();
    assert_eq!(got["transfer"]["state"], "cancelled");
    assert_eq!(got["transfer"]["wait"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn an_unknown_transfer_is_not_found() {
    let r = rig();
    let e = r.transfers.cancel(A).await.unwrap_err();
    assert_eq!((e.status.as_u16(), e.code), (404, "TRANSFER_NOT_FOUND"));
    assert_eq!(e.message, "This transfer is no longer listed.");
    let e = r.transfers.results(A).await.unwrap_err();
    assert_eq!(e.code, "TRANSFER_NOT_FOUND");
}

// ---- V8 ----

fn planned(top: usize, rel: &str, kind: TransferKind, dest_rel: &str) -> Planned {
    Planned {
        top,
        rel: rel.to_string(),
        kind: Some(kind),
        size: (kind == TransferKind::File).then_some(3),
        mtime: Some(MTIME),
        mode: None,
        target: None,
        dest_rel: dest_rel.to_string(),
        error: None,
    }
}

/// A plan from this machine to m1 of `/x/data` (a.txt, sub/, sub/b, c) and `/x/gone`, which
/// could not be read; `data/a.txt` and `data/sub` are taken at Y.
fn ready(op: Op, no_trash: &[&str]) -> Ready {
    let top = |path: &str, trash| Top {
        path: path.to_string(),
        name: path.rsplit('/').next().unwrap().to_string(),
        kind: Some(TransferKind::Dir),
        trash: Some(trash),
        error: None,
    };
    let mut gone = planned(1, "", TransferKind::Dir, "gone");
    gone.kind = None;
    gone.error = Some(json!({"code": "ITEM_GONE", "message": "gone"}));
    Ready {
        op,
        from: "local".into(),
        to: "m1".into(),
        dest: "/y/in".into(),
        tops: vec![top("/x/data", no_trash.is_empty()), top("/x/gone", true)],
        items: vec![
            planned(0, "", TransferKind::Dir, "data"),
            planned(0, "a.txt", TransferKind::File, "data/a.txt"),
            planned(0, "sub", TransferKind::Dir, "data/sub"),
            planned(0, "sub/b", TransferKind::File, "data/sub/b"),
            planned(0, "c", TransferKind::Link, "data/c"),
            gone,
        ],
        conflicts: vec![
            Conflict {
                rel: "data/a.txt".into(),
                existing: Kind::File,
                incoming: Kind::File,
            },
            Conflict {
                rel: "data/sub".into(),
                existing: Kind::File,
                incoming: Kind::Dir,
            },
        ],
        no_trash: no_trash.iter().map(|p| p.to_string()).collect(),
        renamed: Vec::new(),
    }
}

/// Each item's `dest_rel`, answer, state and whether it has an error, in order.
async fn written(db: &Db, t: &str) -> Vec<(String, String, String, bool)> {
    let t = t.to_string();
    db.call(move |c| {
        let mut stmt = c.prepare(
            "SELECT dest_rel, answer, state, error FROM transfer_items WHERE transfer = ?1
             ORDER BY seq",
        )?;
        stmt.query_map([t], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, Option<String>>(3)?.is_some(),
            ))
        })?
        .collect()
    })
    .await
    .unwrap()
}

fn answers(pairs: &[(&str, Answer)]) -> HashMap<String, Answer> {
    pairs.iter().map(|(r, a)| (r.to_string(), *a)).collect()
}

#[tokio::test(start_paused = true)]
async fn the_answers_decide_what_is_written() {
    let r = rig();
    // Nothing runs while this looks at what was written.
    r.add("01JF0000000000000000000000", -1, "m1").await;
    let _held = hold_reads(&r.fake, "01JF0000000000000000000000");
    r.transfers.enqueue(&"x".to_string()).await;
    r.transfers.plans().put_ready(A, ready(Op::Copy, &[]), NOW);
    let got = r
        .transfers
        .start(
            A,
            &answers(&[("data/a.txt", Answer::Keep), ("data/sub", Answer::Skip)]),
            None,
        )
        .await
        .unwrap();
    let t = &got["transfer"];
    assert_eq!(t["id"], A);
    assert_eq!(t["state"], "queued");
    assert_eq!(
        (t["name"].as_str(), t["count"].as_i64()),
        (Some("data"), Some(2))
    );
    // a.txt and the link, not what was under the folder skipped.
    assert_eq!(
        (t["files"].as_i64(), t["bytes"].as_i64()),
        (Some(2), Some(3))
    );
    let s = |v: &str| v.to_string();
    assert_eq!(
        written(&r.db, A).await,
        [
            (s("data"), s("fail"), s("todo"), false),
            (s("data/a.txt"), s("keep"), s("todo"), false),
            (s("data/c"), s("fail"), s("todo"), false),
            (s("gone"), s("fail"), s("failed"), true),
        ]
    );
    // Without answers each conflict is skipped; `replace` is written as it is.
    r.transfers.plans().put_ready(B, ready(Op::Copy, &[]), NOW);
    r.transfers.start(B, &HashMap::new(), None).await.unwrap();
    let rels: Vec<String> = written(&r.db, B).await.into_iter().map(|w| w.0).collect();
    assert_eq!(rels, ["data", "data/c", "gone"]);
    r.transfers.plans().put_ready(C, ready(Op::Copy, &[]), NOW);
    let all = answers(&[
        ("data/a.txt", Answer::Replace),
        ("data/sub", Answer::Replace),
    ]);
    r.transfers.start(C, &all, None).await.unwrap();
    let got: Vec<(String, String)> = written(&r.db, C)
        .await
        .into_iter()
        .map(|w| (w.0, w.1))
        .collect();
    assert_eq!(got[1], (s("data/a.txt"), s("replace")));
    assert_eq!(got[2], (s("data/sub"), s("replace")));
    assert_eq!(got[3], (s("data/sub/b"), s("fail")));
    // A plan is started once.
    let again = r.transfers.start(C, &all, None).await.unwrap_err();
    assert_eq!(again.code, "PLAN_GONE");
}

#[tokio::test(start_paused = true)]
async fn a_move_without_a_trash_needs_the_answer() {
    let r = rig();
    r.transfers
        .plans()
        .put_ready(A, ready(Op::Move, &["/x/data"]), NOW);
    let e = r
        .transfers
        .start(A, &HashMap::new(), None)
        .await
        .unwrap_err();
    assert_eq!((e.status.as_u16(), e.code), (400, "BAD_REQUEST"));
    let e = r
        .transfers
        .start(A, &HashMap::new(), Some("maybe"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "BAD_REQUEST");
    // Still kept after a wrong answer.
    r.transfers
        .start(A, &HashMap::new(), Some("keep"))
        .await
        .unwrap();
    let no_trash = |t: &str| {
        let t = t.to_string();
        let db = r.db.clone();
        async move {
            db.call(move |c| {
                c.query_row("SELECT no_trash FROM transfers WHERE id = ?1", [t], |r| {
                    r.get::<_, Option<String>>(0)
                })
            })
            .await
            .unwrap()
        }
    };
    assert_eq!(no_trash(A).await.as_deref(), Some("keep"));
    let trash: Option<i64> =
        r.db.call(|c| {
            c.query_row(
                "SELECT trash FROM transfer_items WHERE transfer = ?1 AND seq = 0",
                [A],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(trash, Some(0));
    // A copy, or a move whose tops all have a trash, takes none.
    r.transfers.plans().put_ready(B, ready(Op::Copy, &[]), NOW);
    r.transfers
        .start(B, &HashMap::new(), Some("delete"))
        .await
        .unwrap();
    assert_eq!(no_trash(B).await, None);
}

// ---- V11: Details ----

#[tokio::test]
async fn the_results_list_what_failed_or_got_another_name() {
    let r = rig();
    r.add(A, 0, "m1").await;
    r.db.call(|c| {
        c.execute("DELETE FROM transfer_items", [])?;
        let rows = [
            (
                0,
                "/x/gone",
                "",
                "gone",
                Some(r#"{"code":"ITEM_GONE","message":"gone"}"#),
                None,
            ),
            (1, "/x/data", "", "data", None, None),
            (2, "/x/data", "ok.txt", "data/ok.txt", None, None),
            (3, "/x/data", "a:b.png", "data/a_b.png", None, None),
            (
                4,
                "/x/data",
                "k.txt",
                "data/k.txt",
                None,
                Some("data/k (1).txt"),
            ),
        ];
        for (seq, top, rel, dest_rel, error, saved_as) in rows {
            c.execute(
                "INSERT INTO transfer_items (transfer, seq, top, rel, kind, dest_rel, answer,
                                             state, error, saved_as)
                 VALUES (?1, ?2, ?3, ?4, 'file', ?5, 'fail', 'done', ?6, ?7)",
                rusqlite::params![A, seq, top, rel, dest_rel, error, saved_as],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        r.transfers.results(A).await.unwrap(),
        json!({"items": [
            {"rel": "gone", "error": {"code": "ITEM_GONE", "message": "gone"}},
            {"rel": "data/a:b.png", "savedAs": "data/a_b.png"},
            {"rel": "data/k.txt", "savedAs": "data/k (1).txt"},
        ]})
    );
}
