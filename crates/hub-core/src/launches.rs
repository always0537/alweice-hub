//! The sessions this Hub started or took over on its remote machines (PRD-57), in the table
//! `started`: the launch each machine's Hub gave for them, which every later request about the
//! session must show. A launch leaves this Hub only in those requests: the browser and the log
//! never get it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use rusqlite::{OptionalExtension, params};
use tokio::sync::OwnedMutexGuard;

use crate::log::Log;
use crate::machines::MachineId;
use crate::server::Db;

#[cfg(test)]
mod tests;

/// A session of a machine: the machine's id and the session's.
type Key = (MachineId, String);

pub(crate) struct Launches {
    db: Db,
    log: Log,
    turns: Mutex<HashMap<Key, Weak<tokio::sync::Mutex<()>>>>,
}

impl Launches {
    pub(crate) fn new(db: Db, log: Log) -> Launches {
        Launches {
            db,
            log,
            turns: Mutex::default(),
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

    /// The launch this Hub has for the session.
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

    /// Keeps the launch a machine's answer gave (`<session id>:<launch>`) in place of the one
    /// before.
    pub(crate) async fn keep(&self, machine: &MachineId, given: &str) {
        let Some((session, launch)) = given.split_once(':') else {
            return;
        };
        let row = (machine.clone(), session.to_string(), launch.to_string());
        let kept = self
            .db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO started (machine_id, session_id, launch) VALUES (?1, ?2, ?3)
                     ON CONFLICT (machine_id, session_id) DO UPDATE SET launch = excluded.launch",
                    params![row.0, row.1, row.2],
                )
            })
            .await;
        self.logged("keep the launch of a session", kept);
    }

    /// `result`, or `None` once its error is logged.
    fn logged<T>(&self, what: &str, result: Result<T, String>) -> Option<T> {
        result
            .inspect_err(|e| self.log.error(&format!("Couldn't {what}: {e}")))
            .ok()
    }
}
