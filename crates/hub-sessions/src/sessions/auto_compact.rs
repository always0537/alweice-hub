use rusqlite::{Connection, OptionalExtension};

use super::db::{self, internal};
use super::{SessionError, Sessions, Usage};

const DEFAULT_THRESHOLD: u8 = 80;

impl Usage {
    pub(super) fn reaches(self, threshold: u8) -> bool {
        threshold != 0 && self.used * 100 >= u64::from(threshold) * self.size
    }
}

fn default_threshold(conn: &Connection) -> Result<u8, SessionError> {
    let stored = conn
        .query_row("SELECT threshold FROM auto_compact_default", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(internal)?;
    Ok(stored.unwrap_or(DEFAULT_THRESHOLD))
}

fn set_default_threshold(conn: &Connection, threshold: u8) -> Result<(), SessionError> {
    conn.execute(
        "INSERT INTO auto_compact_default (id, threshold) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET threshold = excluded.threshold",
        [threshold],
    )
    .map_err(internal)?;
    Ok(())
}

impl Sessions {
    pub async fn auto_compact_default(&self) -> Result<u8, SessionError> {
        self.with_db(|conn| default_threshold(conn)).await
    }

    pub async fn set_auto_compact_default(&self, threshold: u8) -> Result<(), SessionError> {
        self.with_db(move |conn| set_default_threshold(conn, threshold))
            .await
    }

    pub(super) async fn auto_compact_of(&self, id: &str) -> Result<u8, SessionError> {
        let key = id.to_string();
        self.with_db(move |conn| {
            let row = db::find(conn, &key)?.ok_or(SessionError::SessionNotFound)?;
            row.auto_compact.map_or_else(|| default_threshold(conn), Ok)
        })
        .await
    }
}
