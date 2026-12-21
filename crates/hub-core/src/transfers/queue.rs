//! The queue of transfers (C3b): a planned transfer written to the database, then run one at a
//! time in the order they were asked for (decisions 5, 6). While the one running waits for a
//! machine the next one runs; once that machine is back it goes first among the queued ones,
//! after the one running now. Every decision of the queue is taken holding [`Inner::queue`],
//! so two events never start two transfers. Each change of a transfer is told on this core's
//! bus (`transfers.changed`, I12), and each end or stuck wait to [`Transfers::notices`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use tokio_util::sync::CancellationToken;

use super::TransferId;
use super::plan::{Op, Planned, Plans, Ready, and_above, totals};
use super::run::side::Sides;
use super::run::speed::eta;
use super::run::{EndState, RunEvent, RunHandle, Runner};
use crate::clock::Clock;
use crate::error::ApiError;
use crate::files::manage::conflicts::Answer;
use crate::files::transfer::target::{FileId, Part};
use crate::log::Log;
use crate::server::Db;

/// What a transfer that ended is in.
const ENDED: &str = "('done', 'partial', 'failed', 'cancelled')";
/// How many notices a slow receiver may fall behind by before it misses some.
const NOTICES: usize = 64;
/// How long a transfer that ended stays listed, in seconds (decision 18).
const KEEP_ENDED: i64 = 7 * 24 * 3600;
/// How often the transfers that ended long ago are dropped.
const CLEANUP_EVERY: Duration = Duration::from_secs(6 * 3600);
/// What the transfers' events go out as.
const CHANGED: &str = "transfers.changed";

/// Sends an event on this core's bus: its kind and data.
pub(crate) type Publish = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// An end or a stuck wait, for the pushes (PRD39-S5, S6). `to` is `local` or a machine's id.
#[derive(Debug, Clone)]
// Read by the pushes, which come later.
#[allow(dead_code)]
pub(crate) enum TransferNotice {
    Ended {
        id: String,
        name: String,
        to: String,
        state: EndState,
        failed: u64,
    },
    Stuck {
        id: String,
        name: String,
        to: String,
        wait: Value,
    },
}

#[derive(Clone)]
pub(crate) struct Transfers(Arc<Inner>);

struct Inner {
    db: Db,
    runner: Runner,
    sides: Arc<dyn Sides>,
    clock: Arc<dyn Clock>,
    log: Log,
    publish: Publish,
    plans: Plans,
    queue: Mutex<Queue>,
    notices: broadcast::Sender<TransferNotice>,
}

#[derive(Default)]
struct Queue {
    /// The transfers that have an engine now.
    engines: HashMap<TransferId, Engine>,
    /// Transfers whose engine stopped without an end and left them queued: started again only
    /// once the core starts again, not at once and again.
    stalled: HashSet<TransferId>,
    /// Every engine started, in order.
    #[cfg(test)]
    launched: Vec<TransferId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Waiting,
    /// Back from waiting, until its turn comes.
    Resumed,
}

struct Engine {
    handle: RunHandle,
    cancel: CancellationToken,
    phase: Phase,
    /// Fired once the engine is gone, for a cancel waiting for its end.
    gone: CancellationToken,
}

/// A `transfers` row.
#[derive(Debug, Clone)]
struct Row {
    id: String,
    op: String,
    from: String,
    to: String,
    dest: String,
    name: String,
    count: i64,
    state: String,
    wait: Option<String>,
    files: i64,
    done_files: i64,
    bytes: i64,
    done_bytes: i64,
    failed: i64,
    at: i64,
    ended: Option<i64>,
}

const COLUMNS: &str = "id, op, from_machine, to_machine, dest, name, count, state, wait, files,
                       done_files, bytes, done_bytes, failed, at, ended";

impl Row {
    fn of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
        Ok(Row {
            id: r.get(0)?,
            op: r.get(1)?,
            from: r.get(2)?,
            to: r.get(3)?,
            dest: r.get(4)?,
            name: r.get(5)?,
            count: r.get(6)?,
            state: r.get(7)?,
            wait: r.get(8)?,
            files: r.get(9)?,
            done_files: r.get(10)?,
            bytes: r.get(11)?,
            done_bytes: r.get(12)?,
            failed: r.get(13)?,
            at: r.get(14)?,
            ended: r.get(15)?,
        })
    }

    fn ended(&self) -> bool {
        matches!(
            self.state.as_str(),
            "done" | "partial" | "failed" | "cancelled"
        )
    }

    /// The transfer as the list shows it; `speed` only matters while it runs.
    fn json(&self, speed: Option<u64>) -> Value {
        let speed = speed.filter(|_| self.state == "running");
        let wait: Value = self
            .wait
            .as_deref()
            .and_then(|w| serde_json::from_str(w).ok())
            .unwrap_or(Value::Null);
        let (bytes, done) = (self.bytes.max(0) as u64, self.done_bytes.max(0) as u64);
        json!({
            "id": self.id,
            "op": self.op,
            "from": self.from,
            "to": self.to,
            "dest": self.dest,
            "name": self.name,
            "count": self.count,
            "state": self.state,
            "wait": wait,
            "files": self.files,
            "doneFiles": self.done_files,
            "bytes": self.bytes,
            "doneBytes": self.done_bytes,
            "speed": speed,
            "eta": eta(bytes, done, speed),
            "failed": self.failed,
            "at": self.at,
            "ended": self.ended,
        })
    }
}

/// The last part of a path from either OS.
fn last_part(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// A `transfer_items` row to write.
struct NewItem {
    top: String,
    rel: String,
    kind: Option<String>,
    size: Option<i64>,
    mtime: Option<i64>,
    mode: Option<u32>,
    target: Option<String>,
    dest_rel: String,
    answer: &'static str,
    state: &'static str,
    error: Option<String>,
    trash: Option<i64>,
}

/// The items of `ready` to write once its conflicts are answered, and their rows: one answered
/// `skip`, or not answered, goes with all under it; one answered `replace` or `keep` carries
/// that answer.
fn items_of<'a>(
    ready: &'a Ready,
    answers: &HashMap<String, Answer>,
) -> (Vec<&'a Planned>, Vec<NewItem>) {
    let answered: HashMap<&str, Answer> = ready
        .conflicts
        .iter()
        .map(|c| {
            let answer = answers.get(&c.rel).copied().unwrap_or(Answer::Skip);
            (c.rel.as_str(), answer)
        })
        .collect();
    let answer_of = |rel: &str| answered.get(rel).copied();
    let kept: Vec<&Planned> = ready
        .items
        .iter()
        .filter(|it| !and_above(&it.dest_rel).any(|p| answer_of(p) == Some(Answer::Skip)))
        .collect();
    let rows = kept
        .iter()
        .map(|it| {
            let top = &ready.tops[it.top];
            NewItem {
                top: top.path.clone(),
                rel: it.rel.clone(),
                kind: it
                    .kind
                    .and_then(|k| serde_json::to_value(k).ok())
                    .and_then(|k| k.as_str().map(str::to_string)),
                size: it.size.map(|s| s as i64),
                mtime: it.mtime,
                mode: it.mode,
                target: it.target.clone(),
                dest_rel: it.dest_rel.clone(),
                answer: match answer_of(&it.dest_rel) {
                    Some(Answer::Replace) => "replace",
                    Some(Answer::Keep) => "keep",
                    _ => "fail",
                },
                state: if it.error.is_some() { "failed" } else { "todo" },
                error: it.error.as_ref().map(Value::to_string),
                trash: it
                    .rel
                    .is_empty()
                    .then_some(top.trash)
                    .flatten()
                    .map(i64::from),
            }
        })
        .collect();
    (kept, rows)
}

/// A move whose plan found a top without a trash needs `noTrash`.
fn check_no_trash(ready: &Ready, no_trash: Option<&str>) -> Result<(), ApiError> {
    if ready.op != Op::Move || ready.no_trash.is_empty() {
        return Ok(());
    }
    match no_trash {
        Some("delete" | "keep") => Ok(()),
        _ => Err(ApiError::bad_request("\"noTrash\" must be delete or keep.")),
    }
}

impl Transfers {
    pub(crate) fn new(
        db: Db,
        sides: Arc<dyn Sides>,
        runner: Runner,
        clock: Arc<dyn Clock>,
        log: Log,
        publish: Publish,
    ) -> Transfers {
        Transfers(Arc::new(Inner {
            db,
            runner,
            sides,
            clock,
            log,
            publish,
            plans: Plans::default(),
            queue: Mutex::default(),
            notices: broadcast::channel(NOTICES).0,
        }))
    }

    pub(crate) fn sides(&self) -> &Arc<dyn Sides> {
        &self.0.sides
    }

    pub(crate) fn plans(&self) -> &Plans {
        &self.0.plans
    }

    /// The waits from now on go through `waiter` (a test's, with fake machines).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn replace_waiter_for_test(&self, waiter: super::wait::Waiter) {
        self.0.sides.replace_waiter_for_test(waiter);
    }

    fn internal(&self, context: &str, e: impl std::fmt::Display) -> ApiError {
        self.0.log.error(&format!("{context}: {e}"));
        ApiError::internal()
    }

    /// Every end and every stuck wait from now on (a slow receiver may miss some).
    // Read by the pushes of PRD39-S6, which come later; until then by the tests only.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub(crate) fn notices(&self) -> broadcast::Receiver<TransferNotice> {
        self.0.notices.subscribe()
    }

    /// Starts the planned transfer `plan` (its id stays): written with the answers to its
    /// conflicts, then queued.
    pub(crate) async fn start(
        &self,
        plan: &str,
        answers: &HashMap<String, Answer>,
        no_trash: Option<&str>,
    ) -> Result<Value, ApiError> {
        let ready = self
            .0
            .plans
            .take_ready(plan, self.0.clock.now(), |r| check_no_trash(r, no_trash))?;
        let no_trash = no_trash
            .filter(|_| ready.op == Op::Move && !ready.no_trash.is_empty())
            .map(str::to_string);
        let (kept, items) = items_of(&ready, answers);
        let (files, bytes) = totals(kept.into_iter());
        let (id, at) = (plan.to_string(), self.0.clock.now().saturating_mul(1000));
        let (op, from, to, dest) = (
            ready.op.name(),
            ready.from.clone(),
            ready.to.clone(),
            ready.dest.clone(),
        );
        let name = ready
            .tops
            .first()
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let count = ready.tops.len() as i64;
        let t = id.clone();
        self.0
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let seq: i64 =
                    tx.query_row("SELECT COALESCE(MAX(seq) + 1, 0) FROM transfers", [], |r| {
                        r.get(0)
                    })?;
                tx.execute(
                    "INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count,
                                            state, wait, files, done_files, bytes, done_bytes,
                                            failed, no_trash, seq, at, ended)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued', NULL, ?8, 0, ?9, 0, 0, ?10,
                             ?11, ?12, NULL)",
                    rusqlite::params![
                        t,
                        op,
                        from,
                        to,
                        dest,
                        name,
                        count,
                        files as i64,
                        bytes as i64,
                        no_trash,
                        seq,
                        at
                    ],
                )?;
                {
                    let mut stmt = tx.prepare(
                        "INSERT INTO transfer_items (transfer, seq, top, rel, kind, size, mtime,
                                                     mode, target, dest_rel, answer, state, error,
                                                     trash)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    )?;
                    for (n, it) in items.iter().enumerate() {
                        stmt.execute(rusqlite::params![
                            t,
                            n as i64,
                            it.top,
                            it.rel,
                            it.kind,
                            it.size,
                            it.mtime,
                            it.mode,
                            it.target,
                            it.dest_rel,
                            it.answer,
                            it.state,
                            it.error,
                            it.trash
                        ])?;
                    }
                }
                tx.commit()
            })
            .await
            .map_err(|e| self.internal("start a transfer", e))?;
        self.enqueue(&id).await;
        let transfer = self
            .view(&id)
            .await
            .map_err(|e| self.internal("read a transfer", e))?;
        Ok(json!({ "transfer": transfer }))
    }

    /// Transfer `t`, written as queued, takes its turn.
    pub(crate) async fn enqueue(&self, t: &TransferId) {
        self.publish(t).await;
        self.next().await;
    }

    /// Tells the browsers what transfer `t` is now.
    async fn publish(&self, t: &str) {
        match self.view(t).await {
            Ok(Value::Null) => {}
            Ok(transfer) => (self.0.publish)(CHANGED, json!({ "transfer": transfer })),
            Err(e) => self.0.log.error(&format!("read a transfer: {e}")),
        }
    }

    /// For a wait's `on_change`, which must not wait: tells what transfer `t` is now, soon.
    pub(crate) fn changed(&self, t: &TransferId) {
        let (me, t) = (self.clone(), t.clone());
        tokio::spawn(async move { me.publish(&t).await });
    }

    async fn row(&self, t: &str) -> Result<Option<Row>, String> {
        let t = t.to_string();
        self.0
            .db
            .call(move |c| {
                use rusqlite::OptionalExtension;
                c.query_row(
                    &format!("SELECT {COLUMNS} FROM transfers WHERE id = ?1"),
                    [t],
                    Row::of,
                )
                .optional()
            })
            .await
    }

    /// The speed of each transfer that runs.
    async fn speeds(&self) -> HashMap<TransferId, u64> {
        let queue = self.0.queue.lock().await;
        queue
            .engines
            .iter()
            .filter(|(_, e)| e.phase == Phase::Running)
            .filter_map(|(t, e)| e.handle.speed().map(|s| (t.clone(), s)))
            .collect()
    }

    /// Transfer `t` as the list shows it (`null` once it is not listed).
    async fn view(&self, t: &str) -> Result<Value, String> {
        let speed = self.speeds().await.get(t).copied();
        Ok(self
            .row(t)
            .await?
            .map_or(Value::Null, |row| row.json(speed)))
    }

    /// Every transfer, the newest first.
    pub(crate) async fn list(&self) -> Result<Vec<Value>, ApiError> {
        let speeds = self.speeds().await;
        let rows: Vec<Row> = self
            .0
            .db
            .call(|c| {
                let mut stmt = c.prepare(&format!(
                    "SELECT {COLUMNS} FROM transfers ORDER BY at DESC, rowid DESC"
                ))?;
                stmt.query_map([], Row::of)?.collect()
            })
            .await
            .map_err(|e| self.internal("list the transfers", e))?;
        Ok(rows
            .iter()
            .map(|row| row.json(speeds.get(&row.id).copied()))
            .collect())
    }

    /// When nothing runs: the first queued transfer runs, resumed when it came back from a
    /// wait, started otherwise.
    async fn next(&self) {
        if self.0.runner.gone().is_cancelled() {
            return;
        }
        // What a cancel left on a machine goes before anything starts or goes on.
        self.resend_discards().await;
        let mut queue = self.0.queue.lock().await;
        if self.0.runner.gone().is_cancelled()
            || queue.engines.values().any(|e| e.phase == Phase::Running)
        {
            return;
        }
        let queued: Result<Vec<String>, String> = self
            .0
            .db
            .call(|c| {
                let mut stmt =
                    c.prepare("SELECT id FROM transfers WHERE state = 'queued' ORDER BY seq")?;
                stmt.query_map([], |r| r.get(0))?.collect()
            })
            .await;
        let queued = match queued {
            Ok(queued) => queued,
            Err(e) => {
                self.0.log.error(&format!("read the queue: {e}"));
                return;
            }
        };
        for t in queued {
            if queue.stalled.contains(&t) {
                continue;
            }
            match queue.engines.get_mut(&t) {
                Some(e) if e.phase == Phase::Resumed => {
                    e.phase = Phase::Running;
                    e.handle.resume();
                    return;
                }
                // Its engine wrote it queued and has not said so yet: it is not started twice.
                Some(_) => {}
                None => {
                    #[cfg(test)]
                    queue.launched.push(t.clone());
                    self.launch(&mut queue.engines, t);
                    return;
                }
            }
        }
    }

    /// Starts an engine for transfer `t`, its events read in the background.
    fn launch(&self, engines: &mut HashMap<TransferId, Engine>, t: TransferId) {
        let cancel = CancellationToken::new();
        let mut handle = self.0.runner.start(t.clone(), cancel.clone());
        let mut events = handle.take_events();
        engines.insert(
            t.clone(),
            Engine {
                handle,
                cancel,
                phase: Phase::Running,
                gone: CancellationToken::new(),
            },
        );
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let end = matches!(event, RunEvent::Ended(_));
                me.on_event(&t, event).await;
                if end {
                    return;
                }
            }
            // It stopped without an end (its row could not be read or written, or the core is
            // stopping): its row stays as it is, for the next start of the core.
            // Set aside under the same lock it is dropped with: a `next` between the two would
            // start it again while this engine may still be writing it.
            {
                let mut queue = me.0.queue.lock().await;
                if let Some(e) = queue.engines.remove(&t) {
                    e.gone.cancel();
                }
                queue.stalled.insert(t);
            }
            me.next().await;
        });
    }

    async fn drop_engine(&self, t: &str) {
        if let Some(e) = self.0.queue.lock().await.engines.remove(t) {
            e.gone.cancel();
        }
    }

    async fn on_event(&self, t: &TransferId, event: RunEvent) {
        match event {
            RunEvent::Progress | RunEvent::Running => self.publish(t).await,
            RunEvent::Waiting => {
                if let Some(e) = self.0.queue.lock().await.engines.get_mut(t) {
                    e.phase = Phase::Waiting;
                }
                self.publish(t).await;
                self.next().await;
            }
            RunEvent::Resumed => {
                self.resumed(t).await;
                self.publish(t).await;
                self.next().await;
            }
            RunEvent::Ended(state) => {
                self.publish(t).await;
                self.ended(t, state).await;
                self.drop_engine(t).await;
                self.next().await;
            }
        }
    }

    /// Transfer `t` is back from its wait, written queued by its engine: it goes before every
    /// other queued one.
    async fn resumed(&self, t: &TransferId) {
        let mut queue = self.0.queue.lock().await;
        if let Some(e) = queue.engines.get_mut(t) {
            e.phase = Phase::Resumed;
        }
        let id = t.clone();
        let moved = self
            .0
            .db
            .call(move |c| {
                c.execute(
                    "UPDATE transfers
                     SET seq = (SELECT MIN(seq) - 1 FROM transfers
                                WHERE state = 'queued' AND id <> ?1)
                     WHERE id = ?1 AND EXISTS (SELECT 1 FROM transfers
                                               WHERE state = 'queued' AND id <> ?1)",
                    [id],
                )
            })
            .await;
        if let Err(e) = moved {
            self.0.log.error(&format!("put a transfer first: {e}"));
        }
    }

    /// Tells whoever listens that transfer `t` ended in `state`.
    async fn ended(&self, t: &TransferId, state: EndState) {
        match self.row(t).await {
            Ok(Some(row)) => {
                let _ = self.0.notices.send(TransferNotice::Ended {
                    id: row.id,
                    name: row.name,
                    to: row.to,
                    state,
                    failed: row.failed.max(0) as u64,
                });
            }
            Ok(None) => {}
            Err(e) => self.0.log.error(&format!("read a transfer: {e}")),
        }
    }

    /// Cancels transfer `t`: one that runs, waits or came back from a wait stops, and this
    /// answers once it did; a queued one that never started is cancelled at once. One that
    /// ended stays as it is.
    pub(crate) async fn cancel(&self, t: &str) -> Result<Value, ApiError> {
        let queue = self.0.queue.lock().await;
        let row = self
            .row(t)
            .await
            .map_err(|e| self.internal("read a transfer", e))?
            .ok_or_else(ApiError::transfer_not_found)?;
        if row.ended() {
            drop(queue);
            return Ok(json!({ "transfer": row.json(None) }));
        }
        if let Some(e) = queue.engines.get(t) {
            e.cancel.cancel();
            let gone = e.gone.clone();
            drop(queue);
            gone.cancelled().await;
        } else {
            let (id, ended) = (t.to_string(), self.0.clock.now().saturating_mul(1000));
            self.0
                .db
                .call(move |c| {
                    c.execute(
                        &format!(
                            "UPDATE transfers SET state = 'cancelled', wait = NULL, ended = ?2
                             WHERE id = ?1 AND state NOT IN {ENDED}"
                        ),
                        rusqlite::params![id, ended],
                    )
                })
                .await
                .map_err(|e| self.internal("cancel a transfer", e))?;
            drop(queue);
            self.publish(t).await;
            self.ended(&t.to_string(), EndState::Cancelled).await;
        }
        let transfer = self
            .view(t)
            .await
            .map_err(|e| self.internal("read a transfer", e))?;
        Ok(json!({ "transfer": transfer }))
    }

    /// Once the core has started (decision 10): the transfers that ran or waited are queued
    /// again, first as they were, and the queue goes on. A machine not connected yet is waited
    /// for by the engine, and the next transfer runs meanwhile.
    pub(crate) async fn start_up(&self) {
        let requeued = self
            .0
            .db
            .call(|c| {
                c.execute(
                    "UPDATE transfers SET state = 'queued', wait = NULL
                     WHERE state IN ('running', 'waiting')",
                    [],
                )
            })
            .await;
        if let Err(e) = requeued {
            self.0.log.error(&format!("queue the transfers again: {e}"));
        }
        self.next().await;
    }

    /// The core stops: every engine stops where it is, writing nothing, and none starts again.
    pub(crate) fn stop_all(&self) {
        self.0.runner.stop_all();
    }

    /// Drops the transfers that ended (all of them, or those that ended before `before`) with
    /// their items, and tells the browsers. One whose engine is still here is not: its end is
    /// written before its `Ended` is handled, which reads the row to tell the end once.
    async fn drop_ended(&self, before: Option<i64>) -> Result<Vec<String>, String> {
        let queue = self.0.queue.lock().await;
        let engines: Vec<&TransferId> = queue.engines.keys().collect();
        let engines = json!(engines).to_string();
        let cleared: Vec<String> = self
            .0
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let ids = {
                    let mut stmt = tx.prepare(&format!(
                        "SELECT id FROM transfers
                         WHERE state IN {ENDED}
                               AND (?1 IS NULL OR (ended IS NOT NULL AND ended < ?1))
                               AND id NOT IN (SELECT value FROM json_each(?2))"
                    ))?;
                    stmt.query_map(rusqlite::params![before, engines], |r| r.get(0))?
                        .collect::<rusqlite::Result<Vec<String>>>()?
                };
                let chosen = json!(ids).to_string();
                tx.execute(
                    "DELETE FROM transfer_items
                     WHERE transfer IN (SELECT value FROM json_each(?1))",
                    [&chosen],
                )?;
                tx.execute(
                    "DELETE FROM transfers WHERE id IN (SELECT value FROM json_each(?1))",
                    [&chosen],
                )?;
                tx.commit()?;
                Ok(ids)
            })
            .await?;
        drop(queue);
        if !cleared.is_empty() {
            (self.0.publish)(CHANGED, json!({ "cleared": cleared }));
        }
        Ok(cleared)
    }

    /// `Clear finished`: drops every transfer that ended (decision 18).
    pub(crate) async fn clear(&self) -> Result<Vec<String>, ApiError> {
        self.drop_ended(None)
            .await
            .map_err(|e| self.internal("clear the transfers", e))
    }

    /// Drops what ended more than 7 days ago, and sends again what is left to drop on the
    /// machines.
    pub(crate) async fn cleanup(&self) {
        let before = (self.0.clock.now() - KEEP_ENDED).saturating_mul(1000);
        if let Err(e) = self.drop_ended(Some(before)).await {
            self.0.log.error(&format!("drop the old transfers: {e}"));
        }
        self.resend_discards().await;
    }

    /// [`Transfers::cleanup`] now and every 6 hours, until the core stops.
    pub(crate) fn start_cleanup(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            me.cleanup().await;
            // Timed from now, not from when the first cleanup ends.
            let first = tokio::time::Instant::now() + CLEANUP_EVERY;
            let mut every = tokio::time::interval_at(first, CLEANUP_EVERY);
            loop {
                tokio::select! {
                    _ = me.0.runner.gone().cancelled() => return,
                    _ = every.tick() => me.cleanup().await,
                }
            }
        });
    }

    /// The parts a cancel left on a machine that could not be reached then (I7): each machine
    /// that can be used now gets all of its own in one call, which batches them itself; those
    /// it took are forgotten.
    async fn resend_discards(&self) {
        let rows: Result<Vec<(String, String, String)>, String> = self
            .0
            .db
            .call(|c| {
                let mut stmt = c.prepare("SELECT machine, id, dest FROM transfer_discards")?;
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                self.0.log.error(&format!("read the parts to drop: {e}"));
                return;
            }
        };
        let mut by_machine: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (m, id, dest) in rows {
            by_machine.entry(m).or_default().push((id, dest));
        }
        for (m, rows) in by_machine {
            let Ok(side) = self.0.sides.side(&m).await else {
                continue;
            };
            // One that is no file's id can never be dropped: it is forgotten with the rest.
            let parts: Vec<Part> = rows
                .iter()
                .filter_map(|(id, dest)| {
                    Some(Part {
                        id: FileId::parse(id)?,
                        dest: PathBuf::from(dest),
                    })
                })
                .collect();
            if !parts.is_empty() && side.discard(&parts).await.is_err() {
                continue;
            }
            let ids: Vec<String> = rows.into_iter().map(|(id, _)| id).collect();
            let forgotten = self
                .0
                .db
                .call(move |c| {
                    let tx = c.transaction()?;
                    for id in &ids {
                        tx.execute(
                            "DELETE FROM transfer_discards WHERE machine = ?1 AND id = ?2",
                            rusqlite::params![m, id],
                        )?;
                    }
                    tx.commit()
                })
                .await;
            if let Err(e) = forgotten {
                self.0.log.error(&format!("forget the parts dropped: {e}"));
            }
        }
    }

    /// For PRD39-S5: transfer `t` has waited an hour; tells why it waits.
    // Called by the reconnecting of PRD39-S5, which comes later.
    #[allow(dead_code)]
    pub(crate) async fn notify_stuck(&self, t: &TransferId) {
        match self.row(t).await {
            Ok(Some(row)) => {
                let wait = row
                    .wait
                    .as_deref()
                    .and_then(|w| serde_json::from_str(w).ok())
                    .unwrap_or(Value::Null);
                let _ = self.0.notices.send(TransferNotice::Stuck {
                    id: row.id,
                    name: row.name,
                    to: row.to,
                    wait,
                });
            }
            Ok(None) => {}
            Err(e) => self.0.log.error(&format!("read a transfer: {e}")),
        }
    }

    /// The items of transfer `t` that failed or were put under another name, in the plan's
    /// order: `rel` as X has it, under the top's name.
    pub(crate) async fn results(&self, t: &str) -> Result<Value, ApiError> {
        let id = t.to_string();
        let found = self
            .0
            .db
            .call(move |c| {
                use rusqlite::OptionalExtension;
                let listed = c
                    .query_row("SELECT 1 FROM transfers WHERE id = ?1", [&id], |_| Ok(()))
                    .optional()?;
                if listed.is_none() {
                    return Ok(None);
                }
                let mut stmt = c.prepare(
                    "SELECT top, rel, dest_rel, error, saved_as FROM transfer_items
                     WHERE transfer = ?1 ORDER BY seq",
                )?;
                let rows = stmt
                    .query_map([&id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(Some(rows))
            })
            .await
            .map_err(|e| self.internal("read a transfer's items", e))?
            .ok_or_else(ApiError::transfer_not_found)?;
        let items: Vec<Value> = found
            .into_iter()
            .filter_map(|(top, rel, dest_rel, error, saved_as)| {
                let name = last_part(&top);
                let rel = if rel.is_empty() {
                    name.to_string()
                } else {
                    format!("{name}/{rel}")
                };
                let saved_as = saved_as.or_else(|| (dest_rel != rel).then_some(dest_rel));
                if error.is_none() && saved_as.is_none() {
                    return None;
                }
                let mut item = json!({ "rel": rel });
                if let Some(e) = error {
                    item["error"] = serde_json::from_str(&e).unwrap_or(Value::String(e));
                }
                if let Some(s) = saved_as {
                    item["savedAs"] = json!(s);
                }
                Some(item)
            })
            .collect();
        Ok(json!({ "items": items }))
    }
}

#[cfg(test)]
mod tests;
