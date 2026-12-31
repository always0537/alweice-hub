//! A launch is a secret: the browser and the log never get it, only its SHA-256.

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

const LET_GO_FOR: Duration = Duration::from_secs(60);

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(LAUNCHES_PATH, get(list))
}

async fn list(State(state): State<MachinesState>) -> Response {
    match state.machines.launches().owners().await {
        Ok(owners) => Json(json!({ "owners": owners })).into_response(),
        Err(e) => state.internal("list launches", e).into_response(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Session,
    Terminal,
}

impl Kind {
    pub(crate) fn of_path(path: &str) -> Kind {
        match path.strip_prefix("/api/terminals") {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '?']) => Kind::Terminal,
            _ => Kind::Session,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Kind::Session => "session",
            Kind::Terminal => "terminal",
        }
    }
}

type Key = (MachineId, String);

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

    pub(crate) async fn get(&self, machine: &MachineId, kind: Kind, id: &str) -> Option<String> {
        let key = (machine.clone(), id.to_string());
        let found = self
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT launch FROM started
                     WHERE machine_id = ?1 AND session_id = ?2 AND kind = ?3",
                    params![key.0, key.1, kind.word()],
                    |r| r.get(0),
                )
                .optional()
            })
            .await;
        self.logged(&format!("read the launch of a {}", kind.word()), found)
            .flatten()
    }

    pub(crate) async fn owns(&self, machine: &MachineId, session: &str, owner: &str) -> bool {
        let launch = self.get(machine, Kind::Session, session).await;
        launch.is_some_and(|l| sha256_hex(&l) == owner) || self.let_go.has(machine, session, owner)
    }

    pub(crate) async fn keep(&self, machine: &MachineId, kind: Kind, given: &str) {
        let Some((id, launch)) = given.split_once(':') else {
            return;
        };
        let row = (machine.clone(), id.to_string(), launch.to_string());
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
                    "INSERT INTO started (machine_id, session_id, launch, kind)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (machine_id, session_id) DO UPDATE SET launch = excluded.launch
                     WHERE started.launch <> excluded.launch",
                    params![row.0, row.1, row.2, kind.word()],
                )?;
                if let Some(before) = before.filter(|_| changed > 0 && kind == Kind::Session) {
                    let_go.add(&row.0, &row.1, &before);
                }
                Ok(changed)
            })
            .await;
        self.say_changed(self.logged(&format!("keep the launch of a {}", kind.word()), kept));
    }

    pub(crate) async fn of_machine(
        &self,
        machine: &MachineId,
        kind: Kind,
    ) -> Vec<(String, String)> {
        let machine = machine.clone();
        let rows = self
            .db
            .call(move |conn| {
                let sql = "SELECT session_id, launch FROM started
                           WHERE machine_id = ?1 AND kind = ?2";
                conn.prepare(sql)?
                    .query_map(params![machine, kind.word()], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?
                    .collect()
            })
            .await;
        self.logged("read a machine's launches", rows)
            .unwrap_or_default()
    }

    pub(crate) async fn labels_of_sessions(&self, machine: &MachineId) -> HashMap<String, String> {
        let launches = self.of_machine(machine, Kind::Session).await.into_iter();
        launches
            .map(|(session, launch)| (session, sha256_hex(&launch)))
            .collect()
    }

    pub(crate) async fn settle(
        &self,
        machine: &MachineId,
        kind: Kind,
        before: Vec<(String, String)>,
        owners: &HashMap<String, Option<String>>,
    ) {
        let lost: Vec<(String, String)> = before
            .into_iter()
            .filter(|(id, launch)| {
                owners.get(id).and_then(Option::as_ref) != Some(&sha256_hex(launch))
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
                for (id, launch) in &lost {
                    let deleted = tx.execute(
                        "DELETE FROM started
                         WHERE machine_id = ?1 AND session_id = ?2 AND launch = ?3",
                        params![machine, id, launch],
                    )?;
                    if deleted > 0 {
                        forgotten.push((id, launch));
                    }
                }
                tx.commit()?;
                for (session, launch) in forgotten.iter().filter(|_| kind == Kind::Session) {
                    let_go.add(&machine, session, launch);
                }
                Ok(forgotten.len())
            })
            .await;
        self.say_changed(self.logged("forget launches", forgotten));
    }

    pub(crate) async fn delete_machine(&self, machine: &MachineId) -> Result<usize, String> {
        let machine = machine.clone();
        let let_go = self.let_go.clone();
        let (launches, machines) = self
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let launches: Vec<(String, String, bool)> = tx
                    .prepare(
                        "DELETE FROM started WHERE machine_id = ?1
                         RETURNING session_id, launch, kind = ?2",
                    )?
                    .query_map(params![machine, Kind::Session.word()], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect::<Result<_, _>>()?;
                let machines = tx.execute("DELETE FROM machines WHERE id = ?1", [&machine])?;
                tx.commit()?;
                for (session, launch, _) in launches.iter().filter(|(.., is_session)| *is_session) {
                    let_go.add(&machine, session, launch);
                }
                Ok((launches.len(), machines))
            })
            .await?;
        self.say_changed(Some(launches));
        Ok(machines)
    }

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

    fn say_changed(&self, rows: Option<usize>) {
        if rows.is_some_and(|n| n > 0) {
            (self.publish)("launches.changed", json!({}));
        }
    }

    fn logged<T>(&self, what: &str, result: Result<T, String>) -> Option<T> {
        result
            .inspect_err(|e| self.log.error(&format!("Couldn't {what}: {e}")))
            .ok()
    }
}
