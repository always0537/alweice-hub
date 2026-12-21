//! The queue of transfers (C3b): a planned transfer written to the database, then run one at a
//! time in the order they were asked for (decisions 5, 6). While the one running waits for a
//! machine the next one runs; once that machine is back it goes first among the queued ones,
//! after the one running now. Every decision of the queue is taken holding [`Inner::queue`],
//! so two events never start two transfers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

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
use crate::log::Log;
use crate::server::Db;

/// What a transfer that ended is in.
const ENDED: &str = "('done', 'partial', 'failed', 'cancelled')";
/// How many notices a slow receiver may fall behind by before it misses some.
const NOTICES: usize = 64;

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
    ) -> Transfers {
        Transfers(Arc::new(Inner {
            db,
            runner,
            sides,
            clock,
            log,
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
    pub(crate) async fn enqueue(&self, _t: &TransferId) {
        self.next().await;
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
        let mut queue = self.0.queue.lock().await;
        if queue.engines.values().any(|e| e.phase == Phase::Running) {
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
            me.drop_engine(&t).await;
            me.0.queue.lock().await.stalled.insert(t);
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
            RunEvent::Progress => {}
            RunEvent::Waiting => {
                if let Some(e) = self.0.queue.lock().await.engines.get_mut(t) {
                    e.phase = Phase::Waiting;
                }
                self.next().await;
            }
            RunEvent::Resumed => {
                self.resumed(t).await;
                self.next().await;
            }
            RunEvent::Ended(state) => {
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
            self.ended(&t.to_string(), EndState::Cancelled).await;
        }
        let transfer = self
            .view(t)
            .await
            .map_err(|e| self.internal("read a transfer", e))?;
        Ok(json!({ "transfer": transfer }))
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
