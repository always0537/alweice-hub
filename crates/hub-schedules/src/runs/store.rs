use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, Row, named_params};

use super::{Config, Run, Stage};
use crate::store::as_json;

impl Stage {
    fn to_db(self) -> &'static str {
        match self {
            Stage::Script => "script",
            Stage::Starting => "starting",
            Stage::Working => "working",
            Stage::WaitingUser => "waiting_user",
        }
    }
}

impl FromSql for Stage {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Stage> {
        match value.as_str()? {
            "script" => Ok(Stage::Script),
            "starting" => Ok(Stage::Starting),
            "working" => Ok(Stage::Working),
            "waiting_user" => Ok(Stage::WaitingUser),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

impl FromSql for Config {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Config> {
        serde_json::from_str(value.as_str()?).map_err(FromSqlError::other)
    }
}

fn read(row: &Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: row.get("id")?,
        schedule: row.get("schedule")?,
        config: row.get("config")?,
        stage: row.get("stage")?,
        output: row.get("output")?,
        session: row.get("session")?,
        due_at: row.get("due_at")?,
        by_hand: row.get("by_hand")?,
        started_at: row.get("started_at")?,
        given_up: row.get("given_up")?,
    })
}

pub(crate) fn all(conn: &Connection) -> rusqlite::Result<Vec<Run>> {
    let mut stmt = conn.prepare("SELECT * FROM schedule_runs ORDER BY id")?;
    stmt.query_map([], read)?.collect()
}

pub(crate) fn write(conn: &Connection, run: &Run) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO schedule_runs
             (id, schedule, config, stage, output, session, due_at, by_hand, started_at, given_up)
         VALUES
             (:id, :schedule, :config, :stage, :output, :session, :due_at, :by_hand, :started_at,
              :given_up)",
        named_params! {
            ":id": run.id,
            ":schedule": run.schedule,
            ":config": as_json(&run.config)?,
            ":stage": run.stage.to_db(),
            ":output": run.output,
            ":session": run.session,
            ":due_at": run.due_at,
            ":by_hand": run.by_hand,
            ":started_at": run.started_at,
            ":given_up": run.given_up,
        },
    )?;
    Ok(())
}

pub(crate) fn remove(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM schedule_runs WHERE id = ?1", [id])?;
    Ok(())
}
