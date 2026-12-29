//! The sessions this Hub started or took over on its remote machines (PRD-57), in the table
//! `started`: the launch each machine's Hub gave for them, which every later request about the
//! session must show. A launch leaves this Hub only in those requests: the browser and the log
//! never get it, only its SHA-256: a remote session's `owner` is the one of these when the
//! session is still this Hub's.
//!
//! A session that ended, or that another Hub took over, is found out from its machine's list
//! each time that is read ([`Launches::settle`]). Its last notice may come in only after that, so
//! for a while a launch let go still counts as this Hub's, for the notices alone
//! ([`Launches::owns`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use hub_base::Db;
use hub_base::auth::sha256_hex;
use hub_base::log::Log;
use rusqlite::{OptionalExtension, params};
use serde_json::json;
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

use crate::MachinesState;
use crate::machines::{MachineId, Publish};

#[cfg(test)]
pub(crate) mod tests;

pub const LAUNCHES_PATH: &str = "/api/launches";

/// How long the notices still count a launch let go as this Hub's.
const LET_GO_FOR: Duration = Duration::from_secs(60);

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(LAUNCHES_PATH, get(list))
}

/// `GET /api/launches`: `{"owners": ["<SHA-256>", …]}`, the `owner` of every session on the
/// machines that is this Hub's.
async fn list(State(state): State<MachinesState>) -> Response {
    match state.machines.launches().owners().await {
        Ok(owners) => Json(json!({ "owners": owners })).into_response(),
        Err(e) => state.internal("list launches", e).into_response(),
    }
}

/// A session of a machine: the machine's id and the session's.
type Key = (MachineId, String);

/// The launches let go in the last [`LET_GO_FOR`], as the `owner` they were: their SHA-256 is all
/// the notices need, and nothing can talk to a session with it.
#[derive(Clone, Default)]
struct LetGo(Arc<Mutex<Vec<(Key, String, Instant)>>>);

impl LetGo {
    fn add(&self, machine: &MachineId, session: &str, launch: &str) {
        let key = (machine.clone(), session.to_string());
        self.recent()
            .push((key, sha256_hex(launch), Instant::now()));
    }

    fn has(&self, machine: &MachineId, session: &str, owner: &str) -> bool {
        self.recent()
            .iter()
            .any(|(key, was, _)| key.0 == *machine && key.1 == session && was == owner)
    }

    fn recent(&self) -> MutexGuard<'_, Vec<(Key, String, Instant)>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|(_, _, at)| at.elapsed() < LET_GO_FOR);
        all
    }
}

pub(crate) struct Launches {
    db: Db,
    log: Log,
    publish: Publish,
    turns: Mutex<HashMap<Key, Weak<tokio::sync::Mutex<()>>>>,
    /// Added to while the database is held, so [`Launches::owns`] finds a launch in one or the
    /// other at any time.
    let_go: LetGo,
}

impl Launches {
    pub(crate) fn new(db: Db, log: Log, publish: Publish) -> Launches {
        Launches {
            db,
            log,
            publish,
            turns: Mutex::default(),
            let_go: LetGo::default(),
        }
    }

    /// Waits until nothing else starts or takes over this session; the next one waits until the
    /// guard is dropped.
    pub(crate) async fn turn(&self, machine: &MachineId, session: &str) -> OwnedMutexGuard<()> {
        let turn = {
            let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
            turns.retain(|_, turn| turn.strong_count() > 0);
            let key = (machine.clone(), session.to_string());
            match turns.get(&key).and_then(Weak::upgrade) {
                Some(turn) => turn,
                None => {
                    let turn = Arc::new(tokio::sync::Mutex::new(()));
                    turns.insert(key, Arc::downgrade(&turn));
                    turn
                }
            }
        };
        turn.lock_owned().await
    }

    pub(crate) async fn get(&self, machine: &MachineId, session: &str) -> Option<String> {
        let key = (machine.clone(), session.to_string());
        let found = self
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT launch FROM started WHERE machine_id = ?1 AND session_id = ?2",
                    params![key.0, key.1],
                    |r| r.get(0),
                )
                .optional()
            })
            .await;
        self.logged("read the launch of a session", found).flatten()
    }

    /// Whether `owner`, as a notice of the machine gives it, says the session is this Hub's, or
    /// was until a moment ago.
    pub(crate) async fn owns(&self, machine: &MachineId, session: &str, owner: &str) -> bool {
        let launch = self.get(machine, session).await;
        launch.is_some_and(|l| sha256_hex(&l) == owner) || self.let_go.has(machine, session, owner)
    }

    /// Keeps the launch a machine's answer gave (`<session id>:<launch>`) in place of the one
    /// before.
    pub(crate) async fn keep(&self, machine: &MachineId, given: &str) {
        let Some((session, launch)) = given.split_once(':') else {
            return;
        };
        let row = (machine.clone(), session.to_string(), launch.to_string());
        let let_go = self.let_go.clone();
        let kept = self
            .db
            .call(move |conn| {
                let before: Option<String> = conn
                    .query_row(
                        "SELECT launch FROM started WHERE machine_id = ?1 AND session_id = ?2",
                        params![row.0, row.1],
                        |r| r.get(0),
                    )
                    .optional()?;
                let changed = conn.execute(
                    "INSERT INTO started (machine_id, session_id, launch) VALUES (?1, ?2, ?3)
                     ON CONFLICT (machine_id, session_id) DO UPDATE SET launch = excluded.launch
                     WHERE started.launch <> excluded.launch",
                    params![row.0, row.1, row.2],
                )?;
                if let Some(before) = before.filter(|_| changed > 0) {
                    let_go.add(&row.0, &row.1, &before);
                }
                Ok(changed)
            })
            .await;
        self.say_changed(self.logged("keep the launch of a session", kept));
    }

    pub(crate) async fn of_machine(&self, machine: &MachineId) -> Vec<(String, String)> {
        let machine = machine.clone();
        let rows = self
            .db
            .call(move |conn| {
                conn.prepare("SELECT session_id, launch FROM started WHERE machine_id = ?1")?
                    .query_map([machine], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect()
            })
            .await;
        self.logged("read a machine's launches", rows)
            .unwrap_or_default()
    }

    /// Forgets those of `before` whose session is not this Hub's any more, as `owners` says: the
    /// `owner` of each session in the machine's list. `before` was read before the list was asked
    /// for: one that got its launch since may be missing there, and stays.
    pub(crate) async fn settle(
        &self,
        machine: &MachineId,
        before: Vec<(String, String)>,
        owners: &HashMap<String, Option<String>>,
    ) {
        let lost: Vec<(String, String)> = before
            .into_iter()
            .filter(|(session, launch)| {
                owners.get(session).and_then(Option::as_ref) != Some(&sha256_hex(launch))
            })
            .collect();
        if lost.is_empty() {
            return;
        }
        let machine = machine.clone();
        let let_go = self.let_go.clone();
        let forgotten = self
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let mut forgotten = Vec::new();
                for (session, launch) in &lost {
                    // The launch too: a newer one may have come meanwhile.
                    let deleted = tx.execute(
                        "DELETE FROM started
                         WHERE machine_id = ?1 AND session_id = ?2 AND launch = ?3",
                        params![machine, session, launch],
                    )?;
                    if deleted > 0 {
                        forgotten.push((session, launch));
                    }
                }
                tx.commit()?;
                for (session, launch) in &forgotten {
                    let_go.add(&machine, session, launch);
                }
                Ok(forgotten.len())
            })
            .await;
        self.say_changed(self.logged("forget launches", forgotten));
    }

    /// Deletes the machine's row, and its launches with it; how many machines that were.
    pub(crate) async fn delete_machine(&self, machine: &MachineId) -> Result<usize, String> {
        let machine = machine.clone();
        let let_go = self.let_go.clone();
        let (launches, machines) = self
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let launches: Vec<(String, String)> = tx
                    .prepare(
                        "DELETE FROM started WHERE machine_id = ?1 RETURNING session_id, launch",
                    )?
                    .query_map([&machine], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                let machines = tx.execute("DELETE FROM machines WHERE id = ?1", [&machine])?;
                tx.commit()?;
                for (session, launch) in &launches {
                    let_go.add(&machine, session, launch);
                }
                Ok((launches.len(), machines))
            })
            .await?;
        self.say_changed(Some(launches));
        Ok(machines)
    }

    /// The SHA-256 of every launch.
    async fn owners(&self) -> Result<Vec<String>, String> {
        let launches: Vec<String> = self
            .db
            .call(|conn| {
                conn.prepare("SELECT launch FROM started")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .await?;
        Ok(launches.iter().map(|l| sha256_hex(l)).collect())
    }

    /// Tells the browsers when `rows` of the table changed.
    fn say_changed(&self, rows: Option<usize>) {
        if rows.is_some_and(|n| n > 0) {
            (self.publish)("launches.changed", json!({}));
        }
    }

    /// `result`, or `None` once its error is logged.
    fn logged<T>(&self, what: &str, result: Result<T, String>) -> Option<T> {
        result
            .inspect_err(|e| self.log.error(&format!("Couldn't {what}: {e}")))
            .ok()
    }
}
