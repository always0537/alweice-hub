use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_files::manage::conflicts::Answer;
use hub_files::transfer::target::{FileId, Part};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use tokio_util::sync::CancellationToken;

use super::TransferId;
use super::plan::{Op, Planned, Plans, Ready, and_above, totals};
use super::run::side::Sides;
use super::run::speed::eta;
use super::run::{EndState, RunEvent, RunHandle, Runner};
use crate::errors;

const ENDED: &str = "('done', 'partial', 'failed', 'cancelled')";
const NOTICES: usize = 64;
const KEEP_ENDED: i64 = 7 * 24 * 3600;
const CLEANUP_EVERY: Duration = Duration::from_secs(6 * 3600);
const CHANGED: &str = "transfers.changed";

pub(crate) type Publish = Arc<dyn Fn(&str, Value) + Send + Sync>;

#[derive(Debug, Clone)]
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
    engines: HashMap<TransferId, Engine>,
    stalled: HashSet<TransferId>,
    #[cfg(test)]
    launched: Vec<TransferId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Waiting,
    Resumed,
}

struct Engine {
    handle: RunHandle,
    cancel: CancellationToken,
    phase: Phase,
    gone: CancellationToken,
}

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

fn last_part(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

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

    #[cfg(feature = "test-hooks")]
    pub(crate) fn replace_waiter_for_test(&self, waiter: super::wait::Waiter) {
        self.0.sides.replace_waiter_for_test(waiter);
    }

    fn internal(&self, context: &str, e: impl std::fmt::Display) -> ApiError {
        self.0.log.error(&format!("{context}: {e}"));
        ApiError::internal()
    }

    pub(crate) fn notices(&self) -> broadcast::Receiver<TransferNotice> {
        self.0.notices.subscribe()
    }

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
                let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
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

    pub(crate) async fn enqueue(&self, t: &TransferId) {
        self.publish(t).await;
        self.next().await;
    }

    async fn publish(&self, t: &str) {
        match self.view(t).await {
            Ok(Value::Null) => {}
            Ok(transfer) => (self.0.publish)(CHANGED, json!({ "transfer": transfer })),
            Err(e) => self.0.log.error(&format!("read a transfer: {e}")),
        }
    }

    pub(crate) fn changed(&self, t: &TransferId) {
        let (me, t) = (self.clone(), t.clone());
        tokio::spawn(async move { me.publish(&t).await });
    }

    pub(crate) fn stuck(&self, t: &TransferId) {
        let (me, t) = (self.clone(), t.clone());
        tokio::spawn(async move { me.notify_stuck(&t).await });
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

    async fn speeds(&self) -> HashMap<TransferId, u64> {
        let queue = self.0.queue.lock().await;
        queue
            .engines
            .iter()
            .filter(|(_, e)| e.phase == Phase::Running)
            .filter_map(|(t, e)| e.handle.speed().map(|s| (t.clone(), s)))
            .collect()
    }

    async fn view(&self, t: &str) -> Result<Value, String> {
        let speed = self.speeds().await.get(t).copied();
        Ok(self
            .row(t)
            .await?
            .map_or(Value::Null, |row| row.json(speed)))
    }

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

    async fn next(&self) {
        if self.0.runner.gone().is_cancelled() {
            return;
        }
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
                if let Some(e) = self.0.queue.lock().await.engines.get_mut(t) {
                    e.phase = Phase::Resumed;
                }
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

    pub(crate) async fn cancel(&self, t: &str) -> Result<Value, ApiError> {
        let queue = self.0.queue.lock().await;
        let row = self
            .row(t)
            .await
            .map_err(|e| self.internal("read a transfer", e))?
            .ok_or_else(errors::transfer_not_found)?;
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

    pub(crate) async fn start_up(&self) {
        let requeued = self
            .0
            .db
            .call(|c| {
                c.execute(
                    "UPDATE transfers SET seq = o.place, state = 'queued', wait = NULL
                     FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY state = 'queued', seq) - 1
                                      AS place
                           FROM transfers WHERE state IN ('running', 'waiting', 'queued')) AS o
                     WHERE transfers.id = o.id",
                    [],
                )
            })
            .await;
        if let Err(e) = requeued {
            self.0.log.error(&format!("queue the transfers again: {e}"));
        }
        self.next().await;
    }

    pub(crate) fn stop_all(&self) {
        self.0.runner.stop_all();
    }

    async fn drop_ended(&self, before: Option<i64>) -> Result<Vec<String>, String> {
        let queue = self.0.queue.lock().await;
        let engines: Vec<&TransferId> = queue.engines.keys().collect();
        let engines = json!(engines).to_string();
        let cleared: Vec<String> = self
            .0
            .db
            .call(move |c| {
                let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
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

    pub(crate) async fn clear(&self) -> Result<Vec<String>, ApiError> {
        self.drop_ended(None)
            .await
            .map_err(|e| self.internal("clear the transfers", e))
    }

    pub(crate) async fn cleanup(&self) {
        let before = (self.0.clock.now() - KEEP_ENDED).saturating_mul(1000);
        if let Err(e) = self.drop_ended(Some(before)).await {
            self.0.log.error(&format!("drop the old transfers: {e}"));
        }
        self.resend_discards().await;
    }

    pub(crate) fn start_cleanup(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            me.cleanup().await;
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
            .ok_or_else(errors::transfer_not_found)?;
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
