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
    /// What went out on the bus: each event's kind and data.
    published: Arc<std::sync::Mutex<Vec<(String, Value)>>>,
}

fn rig() -> Rig {
    rig_with(|_, fake| Arc::new(FakeSides(fake)))
}

/// A rig whose sides `sides` makes, from its database and fake machines.
fn rig_with(sides: impl FnOnce(Db, Arc<Fake>) -> Arc<dyn Sides>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(crate::store::open(dir.path()).unwrap());
    let fake = Fake::new();
    let clock = Arc::new(ManualClock::new(NOW));
    let sides = sides(db.clone(), fake.clone());
    let runner = Runner::new(db.clone(), sides.clone(), clock.clone());
    let published: Arc<std::sync::Mutex<Vec<(String, Value)>>> = Arc::default();
    let out = published.clone();
    let publish: Publish = Arc::new(move |kind: &str, data: Value| {
        out.lock().unwrap().push((kind.to_string(), data));
    });
    let transfers = Transfers::new(
        db.clone(),
        sides,
        runner,
        clock.clone(),
        Log::new(dir.path()),
        publish,
    );
    Rig {
        _dir: dir,
        db,
        fake,
        transfers,
        clock,
        published,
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
    assert_eq!(r.seq(A).await, 0);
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

#[tokio::test(start_paused = true)]
async fn a_folder_that_did_not_arrive_is_told_and_listed() {
    let r = rig();
    r.add(A, 0, "m1").await;
    r.db.call(|c| {
        c.execute(
            "INSERT INTO transfer_items (transfer, seq, top, rel, kind, dest_rel, answer, state)
             VALUES (?1, 2, ?2, 'd', 'dir', ?3, 'fail', 'todo')",
            rusqlite::params![A, format!("/x/{A}"), format!("{A}/d")],
        )
    })
    .await
    .unwrap();
    r.fake.hook(|call| {
        (call == "finish 2 dir")
            .then(|| Act::Fail(SideError::item("PERMISSION_DENIED", "not allowed")))
    });
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "partial").await;
    r.idle(1).await;
    match notices.try_recv().unwrap() {
        TransferNotice::Ended { state, failed, .. } => {
            assert_eq!((state, failed), (EndState::Partial, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        r.transfers.results(A).await.unwrap(),
        json!({"items": [
            {"rel": format!("{A}/d"),
             "error": {"code": "PERMISSION_DENIED", "message": "not allowed"}},
        ]})
    );
}

impl Rig {
    async fn set(&self, t: &str, state: &str, wait: Option<&str>, ended: Option<i64>) {
        let (t, state, wait) = (t.to_string(), state.to_string(), wait.map(str::to_string));
        self.db
            .call(move |c| {
                c.execute(
                    "UPDATE transfers SET state = ?2, wait = ?3, ended = ?4 WHERE id = ?1",
                    rusqlite::params![t, state, wait, ended],
                )
            })
            .await
            .unwrap();
    }

    /// Every row of both tables, as text.
    async fn snapshot(&self) -> String {
        self.db
            .call(|c| {
                let mut out = String::new();
                for sql in [
                    "SELECT id, state, wait, done_files, done_bytes, failed, seq, ended
                     FROM transfers ORDER BY id",
                    "SELECT transfer, seq, state, error, saved_as, dest_rel
                     FROM transfer_items ORDER BY transfer, seq",
                    "SELECT machine, id, dest FROM transfer_discards ORDER BY machine, id",
                ] {
                    let mut stmt = c.prepare(sql)?;
                    let n = stmt.column_count();
                    let rows = stmt.query_map([], |r| {
                        (0..n)
                            .map(|i| {
                                r.get::<_, rusqlite::types::Value>(i)
                                    .map(|v| format!("{v:?}"))
                            })
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })?;
                    for row in rows {
                        out.push_str(&row?.join("|"));
                        out.push('\n');
                    }
                }
                Ok(out)
            })
            .await
            .unwrap()
    }

    fn events(&self) -> Vec<Value> {
        self.published
            .lock()
            .unwrap()
            .iter()
            .map(|(kind, data)| {
                assert_eq!(kind, "transfers.changed");
                data.clone()
            })
            .collect()
    }

    async fn ids(&self) -> Vec<String> {
        self.db
            .call(|c| {
                let mut stmt = c.prepare("SELECT id FROM transfers ORDER BY id")?;
                stmt.query_map([], |r| r.get(0))?.collect()
            })
            .await
            .unwrap()
    }
}

// ---- V12: what goes out on the bus ----

#[tokio::test(start_paused = true)]
async fn each_change_of_a_transfer_goes_out() {
    let r = rig();
    r.add(A, 0, "m1").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "done").await;
    r.idle(1).await;
    let events = r.events();
    let states: Vec<&str> = events
        .iter()
        .map(|e| e["transfer"]["state"].as_str().unwrap())
        .collect();
    assert_eq!(states.first(), Some(&"queued"));
    assert_eq!(states.last(), Some(&"done"));
    assert!(events.iter().all(|e| e["transfer"]["id"] == A));
}

// ---- V13 ----

#[tokio::test(start_paused = true)]
async fn after_a_restart_what_ran_or_waited_is_queued_first_and_goes_on() {
    let r = rig();
    let sem = Arc::new(Semaphore::new(0));
    let held = sem.clone();
    r.fake
        .hook(move |call| call.starts_with("read ").then(|| Act::Hold(held.clone())));
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m1").await;
    r.add(C, 2, "m1").await;
    r.set(A, "running", None, None).await;
    r.set(
        B,
        "waiting",
        Some(r#"{"machine":"m1","why":"offline","need":null}"#),
        None,
    )
    .await;
    let mut notices = r.transfers.notices();
    r.transfers.start_up().await;
    r.until(A, "running").await;
    let wait: Option<String> =
        r.db.call(|c| {
            c.query_row("SELECT wait FROM transfers WHERE id = ?1", [B], |r| {
                r.get(0)
            })
        })
        .await
        .unwrap();
    assert_eq!((r.state(B).await, wait), ("queued".to_string(), None));
    assert_eq!((r.seq(A).await, r.seq(B).await, r.seq(C).await), (0, 1, 2));
    assert_eq!(r.state(C).await, "queued");
    sem.add_permits(100);
    r.until(C, "done").await;
    let order: Vec<String> = ends(&mut notices).into_iter().map(|e| e.0).collect();
    assert_eq!(order, [A, B, C]);
}

/// Machine `m` is being connected as the core starts, until the token fires.
fn connecting(fake: &Fake, m: &str) -> CancellationToken {
    let over = CancellationToken::new();
    let mut tries = fake.first_tries.lock().unwrap();
    tries.insert(m.to_string(), over.clone());
    over
}

#[tokio::test(start_paused = true)]
async fn after_a_restart_a_machine_connected_sooner_does_not_change_the_order() {
    let r = rig();
    let (m1, m2) = (connecting(&r.fake, "m1"), connecting(&r.fake, "m2"));
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m1").await;
    r.add(C, 2, "m2").await;
    r.set(A, "running", None, None).await;
    let mut notices = r.transfers.notices();
    r.transfers.start_up().await;
    m2.cancel();
    r.idle(20).await;
    for t in [A, B, C] {
        assert_eq!(r.state(t).await, "queued", "{t}");
    }
    m1.cancel();
    r.until(C, "done").await;
    r.idle(1).await;
    let order: Vec<String> = ends(&mut notices).into_iter().map(|e| e.0).collect();
    assert_eq!(order, [A, B, C]);
    // None of them waited: each had its machine when its turn came.
    assert!(r.fake.waits.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn after_a_restart_a_machine_that_cannot_be_connected_lets_the_next_run() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let held = down_and_held(&r.fake, "m1", down.clone(), C);
    let gate = gate(&r.fake);
    let m1 = connecting(&r.fake, "m1");
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m1").await;
    r.add(C, 2, "m2").await;
    r.set(A, "running", None, None).await;
    let mut notices = r.transfers.notices();
    r.transfers.start_up().await;
    r.idle(5).await;
    assert_eq!(r.state(C).await, "queued");
    m1.cancel();
    r.until(C, "running").await;
    r.until(B, "waiting").await;
    assert_eq!(r.state(A).await, "waiting");
    // Both are back while C runs: they go on in the order they had.
    r.idle(2).await;
    down.store(false, Ordering::SeqCst);
    gate.notify_waiters();
    r.until(A, "queued").await;
    r.until(B, "queued").await;
    held.add_permits(10);
    r.until(B, "done").await;
    r.idle(1).await;
    let order: Vec<String> = ends(&mut notices).into_iter().map(|e| e.0).collect();
    assert_eq!(order, [C, A, B]);
}

#[tokio::test(start_paused = true)]
async fn after_a_restart_what_ran_goes_before_what_was_queued_again() {
    let r = rig();
    // A came back from a wait and waited for its turn while B ran.
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m1").await;
    r.add(C, 2, "m1").await;
    r.set(B, "running", None, None).await;
    let mut notices = r.transfers.notices();
    r.transfers.start_up().await;
    r.until(C, "done").await;
    r.idle(1).await;
    let order: Vec<String> = ends(&mut notices).into_iter().map(|e| e.0).collect();
    assert_eq!(order, [B, A, C]);
}

#[tokio::test(start_paused = true)]
async fn one_whose_machine_is_still_being_connected_is_cancelled() {
    let r = rig();
    let _m1 = connecting(&r.fake, "m1");
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m2").await;
    r.transfers.start_up().await;
    r.idle(1).await;
    let got = r.transfers.cancel(A).await.unwrap();
    assert_eq!(got["transfer"]["state"], "cancelled");
    r.until(B, "done").await;
}

// ---- V19 ----

#[tokio::test(start_paused = true)]
async fn when_the_core_stops_every_engine_stops_writing_nothing() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let _held = down_and_held(&r.fake, "m2", down, B);
    let _gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.add(B, 1, "m1").await;
    r.add(C, 2, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "waiting").await;
    r.until(B, "running").await;
    r.idle(3).await;
    let before = r.snapshot().await;
    let published = r.events().len();
    r.transfers.stop_all();
    r.idle(30).await;
    assert_eq!(r.snapshot().await, before);
    assert!(r.transfers.0.queue.lock().await.engines.is_empty());
    assert!(ends(&mut notices).is_empty());
    assert_eq!(r.events().len(), published);
    assert_eq!(r.reads(C), 0);
}

// ---- V14 ----

const DAY: i64 = 24 * 3600;

#[tokio::test(start_paused = true)]
async fn what_ended_7_days_ago_is_dropped() {
    let r = rig();
    r.add(A, 0, "m1").await;
    r.add(B, 1, "m1").await;
    r.add(C, 2, "m1").await;
    let now = NOW * 1000;
    r.set(A, "done", None, Some(now - (7 * DAY + 1) * 1000))
        .await;
    r.set(B, "failed", None, Some(now - 7 * DAY * 1000)).await;
    // Still queued: never dropped, however old.
    r.db.call(|c| c.execute("UPDATE transfers SET at = 0 WHERE id = ?1", [C]))
        .await
        .unwrap();
    let id = A.to_string();
    r.transfers.cleanup().await;
    assert_eq!(r.ids().await, [B, C]);
    let items: i64 =
        r.db.call(move |c| {
            c.query_row(
                "SELECT COUNT(*) FROM transfer_items WHERE transfer = ?1",
                [id],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(items, 0);
    assert_eq!(r.events(), [json!({"cleared": [A]})]);
    r.transfers.cleanup().await;
    assert_eq!(r.events().len(), 1);
}

async fn add_discards(db: &Db, rows: &[(&str, &str)]) {
    let rows: Vec<(String, String)> = rows
        .iter()
        .map(|(m, id)| (m.to_string(), id.to_string()))
        .collect();
    db.call(move |c| {
        for (m, id) in &rows {
            c.execute(
                "INSERT INTO transfer_discards (machine, id, dest) VALUES (?1, ?2, '/y/in/f')",
                rusqlite::params![m, id],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
}

async fn discards(db: &Db) -> i64 {
    db.call(|c| c.query_row("SELECT COUNT(*) FROM transfer_discards", [], |r| r.get(0)))
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn the_parts_left_to_drop_are_sent_once_their_machine_can_be_used() {
    let r = rig();
    let one = format!("{A}-1");
    let two = format!("{A}-2");
    add_discards(&r.db, &[("m1", &one), ("m1", &two)]).await;
    let down = Arc::new(AtomicBool::new(true));
    let flag = down.clone();
    r.fake.hook(move |call| {
        (call == "side m1" && flag.load(Ordering::SeqCst))
            .then_some(Act::Fail(SideError::Machine(LinkError::MachineOffline)))
    });
    r.transfers.cleanup().await;
    assert_eq!(discards(&r.db).await, 2);
    assert!(r.fake.calls().iter().all(|c| !c.starts_with("discard")));
    down.store(false, Ordering::SeqCst);
    r.transfers.cleanup().await;
    assert_eq!(discards(&r.db).await, 0);
    let sent: Vec<String> = r
        .fake
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("discard"))
        .collect();
    assert_eq!(sent, ["discard 1,2"]);
}

#[tokio::test(start_paused = true)]
async fn the_parts_left_to_drop_go_before_a_transfer_starts() {
    let r = rig();
    add_discards(&r.db, &[("m1", &format!("{C}-4"))]).await;
    r.add(A, 0, "m1").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "done").await;
    assert_eq!(discards(&r.db).await, 0);
    let calls = r.fake.calls();
    let dropped = calls.iter().position(|c| c == "discard 4").unwrap();
    let read = calls.iter().position(|c| c.starts_with("read ")).unwrap();
    assert!(dropped < read, "{calls:?}");
}

// ---- V11: clearing ----

#[tokio::test(start_paused = true)]
async fn clearing_drops_only_what_ended() {
    let r = rig();
    for (n, t) in [A, B, C].iter().enumerate() {
        r.add(t, n as i64, "m1").await;
    }
    r.set(A, "partial", None, Some(1)).await;
    r.set(B, "cancelled", None, Some(2)).await;
    let cleared = r.transfers.clear().await.unwrap();
    assert_eq!(cleared.len(), 2);
    assert_eq!(r.ids().await, [C]);
    assert_eq!(r.events().len(), 1);
    let mut got: Vec<String> = r.events()[0]["cleared"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    got.sort();
    assert_eq!(got, [A, B]);
    assert!(r.transfers.clear().await.unwrap().is_empty());
    assert_eq!(r.events().len(), 1);
}

#[tokio::test]
async fn a_write_elsewhere_is_waited_for() {
    let r = rig();
    r.add(A, 0, "m1").await;
    r.set(A, "done", None, Some(1)).await;
    let writer = crate::store::write_elsewhere(r._dir.path());
    let cleared = r.transfers.clear().await;
    writer.join().unwrap();
    assert_eq!(cleared.unwrap(), [A]);

    r.transfers.plans().put_ready(B, ready(Op::Copy, &[]), NOW);
    let writer = crate::store::write_elsewhere(r._dir.path());
    let started = r.transfers.start(B, &HashMap::new(), None).await;
    writer.join().unwrap();
    assert_eq!(started.unwrap()["transfer"]["id"], B);
}

// ---- V16 ----

#[tokio::test(start_paused = true)]
async fn an_end_and_a_stuck_wait_are_noticed() {
    let r = rig();
    r.add(A, 0, "m1").await;
    // One item failed already: the transfer ends partial.
    r.db.call(|c| {
        c.execute(
            "INSERT INTO transfer_items (transfer, seq, top, rel, kind, size, dest_rel, answer,
                                         state, error)
             VALUES (?1, 2, '/x/a', 'g', 'file', 1, 'a/g', 'fail', 'failed',
                     '{\"code\":\"ITEM_GONE\",\"message\":\"gone\"}')",
            [A],
        )
    })
    .await
    .unwrap();
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "partial").await;
    r.idle(1).await;
    match notices.try_recv().unwrap() {
        TransferNotice::Ended {
            id,
            name,
            to,
            state,
            failed,
        } => {
            assert_eq!((id.as_str(), name.as_str(), to.as_str()), (A, A, "m1"));
            assert_eq!((state, failed), (EndState::Partial, 1));
        }
        other => panic!("{other:?}"),
    }
    assert!(notices.try_recv().is_err(), "told once");
    r.add(B, 1, "m2").await;
    r.set(
        B,
        "waiting",
        Some(r#"{"machine":"m2","why":"offline","need":null}"#),
        None,
    )
    .await;
    r.transfers.notify_stuck(&B.to_string()).await;
    match notices.try_recv().unwrap() {
        TransferNotice::Stuck { id, name, to, wait } => {
            assert_eq!((id.as_str(), name.as_str(), to.as_str()), (B, B, "m2"));
            assert_eq!(
                wait,
                json!({"machine": "m2", "why": "offline", "need": null})
            );
        }
        other => panic!("{other:?}"),
    }
}

// ---- PRD39-S5 V11: a wait of an hour reaches the notices ----

/// A machine that stays offline.
struct Offline;

#[async_trait::async_trait]
impl crate::transfers::wait::Links for Offline {
    async fn client(
        &self,
        _m: &crate::machines::MachineId,
    ) -> Result<crate::machines::datalink::TransferClient, LinkError> {
        Err(LinkError::MachineOffline)
    }
}

#[async_trait::async_trait]
impl crate::transfers::wait::Probe for Offline {
    async fn reason(&self, _m: &crate::machines::MachineId) -> Option<crate::transfers::wait::Why> {
        Some(crate::transfers::wait::Why::Offline)
    }

    async fn connect(&self, _m: &crate::machines::MachineId) {}
}

/// The fake machines, waited for by a real waiter.
struct WaiterSides {
    fake: Arc<Fake>,
    waiter: crate::transfers::wait::Waiter,
}

#[async_trait::async_trait]
impl Sides for WaiterSides {
    async fn side(
        &self,
        m: &crate::machines::MachineId,
    ) -> Result<Arc<dyn crate::transfers::run::side::Side>, SideError> {
        FakeSides(self.fake.clone()).side(m).await
    }

    async fn wait(
        &self,
        t: &TransferId,
        m: &crate::machines::MachineId,
        cancel: &tokio_util::sync::CancellationToken,
        _broke: Option<crate::transfers::run::side::BrokeOff>,
    ) -> Result<Arc<dyn crate::transfers::run::side::Side>, crate::transfers::wait::Cancelled> {
        self.waiter.until_usable(t, m, cancel).await?;
        Ok(self.fake.clone())
    }
}

#[tokio::test(start_paused = true)]
async fn a_transfer_that_waits_an_hour_is_noticed_stuck() {
    let queue: Arc<std::sync::OnceLock<Transfers>> = Arc::default();
    let told = queue.clone();
    let r = rig_with(move |db, fake| {
        let waiter = crate::transfers::wait::Waiter::new(
            db,
            Arc::new(Offline),
            Arc::new(|_: &TransferId| {}),
            Arc::new(move |t: &TransferId| {
                if let Some(transfers) = told.get() {
                    transfers.stuck(t);
                }
            }),
        );
        Arc::new(WaiterSides { fake, waiter })
    });
    let _ = queue.set(r.transfers.clone());
    let down = Arc::new(AtomicBool::new(true));
    let _held = down_and_held(&r.fake, "m1", down, B);
    r.add(A, 0, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "waiting").await;
    r.idle(3590).await;
    assert!(notices.try_recv().is_err(), "not yet");
    r.idle(20).await;
    match notices.try_recv().unwrap() {
        TransferNotice::Stuck { id, to, wait, .. } => {
            assert_eq!((id.as_str(), to.as_str()), (A, "m1"));
            assert_eq!(
                wait,
                json!({"machine": "m1", "why": "offline", "need": null})
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(notices.try_recv().is_err(), "told once");
}

// ---- A stalled engine is set aside under one lock (review of 5dbca9f) ----

/// Real time: the race is between tasks waiting for the queue's lock, which is fair.
#[tokio::test]
async fn an_engine_that_stops_without_an_end_is_not_started_again_meanwhile() {
    let r = rig();
    // Not a ULID: its engine stops at once, without an end.
    r.add("bad", 0, "m1").await;
    {
        let mut queue = r.transfers.0.queue.lock().await;
        queue.launched.push("bad".to_string());
        r.transfers.launch(&mut queue.engines, "bad".to_string());
        // A task waiting for a lock cannot be seen, so these two waits only put them in line:
        // the reader, which saw the events end, then another event's `next`. Were a wait too
        // short the race would not be met and the test would pass without proving anything; it
        // cannot fail for it.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let other = r.transfers.clone();
        let next = tokio::spawn(async move { other.next().await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(queue);
        next.await.unwrap();
    }
    for _ in 0..500 {
        if r.transfers.0.queue.lock().await.stalled.contains("bad") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let queue = r.transfers.0.queue.lock().await;
    assert_eq!(queue.launched, ["bad"]);
    assert!(queue.stalled.contains("bad"));
    assert!(queue.engines.is_empty());
}

// ---- Running is told at once (review of 5dbca9f) ----

/// The states of transfer `t`'s events, in order.
fn states_of(r: &Rig, t: &str) -> Vec<String> {
    r.events()
        .iter()
        .filter(|e| e["transfer"]["id"] == t)
        .map(|e| e["transfer"]["state"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn running_is_told_when_a_transfer_starts_and_when_its_turn_comes_back() {
    let r = rig();
    let down = Arc::new(AtomicBool::new(true));
    let held = down_and_held(&r.fake, "m2", down.clone(), B);
    let gate = gate(&r.fake);
    r.add(A, 0, "m2").await;
    r.add(B, 1, "m1").await;
    r.transfers.enqueue(&A.to_string()).await;
    r.until(B, "running").await;
    r.idle(1).await;
    // B holds on its read: no progress tells it runs.
    assert_eq!(states_of(&r, B), ["running"]);
    assert_eq!(&states_of(&r, A)[..2], ["queued", "running"]);
    down.store(false, Ordering::SeqCst);
    gate.notify_one();
    r.until(A, "queued").await;
    r.idle(1).await;
    let before = states_of(&r, A).len();
    held.add_permits(10);
    r.until(A, "done").await;
    r.idle(1).await;
    let after = states_of(&r, A);
    assert_eq!(after[before - 1], "queued");
    assert_eq!(after[before], "running", "{after:?}");
}

// ---- Clearing leaves a transfer whose end is not told yet (review of 5dbca9f) ----

#[tokio::test(start_paused = true)]
async fn clearing_leaves_a_transfer_whose_engine_is_still_here() {
    let r = rig();
    let held = hold_reads(&r.fake, A);
    r.add(A, 0, "m1").await;
    let mut notices = r.transfers.notices();
    r.transfers.enqueue(&A.to_string()).await;
    r.until(A, "running").await;
    // As its engine writes its end before the queue handles its `Ended`.
    r.set(A, "done", None, Some(1)).await;
    assert!(r.transfers.clear().await.unwrap().is_empty());
    r.transfers.cleanup().await;
    assert_eq!(r.ids().await, [A]);
    held.add_permits(10);
    r.until(A, "done").await;
    r.idle(1).await;
    assert_eq!(ends(&mut notices), [(A.to_string(), EndState::Done)]);
    assert_eq!(r.transfers.clear().await.unwrap(), [A]);
}
