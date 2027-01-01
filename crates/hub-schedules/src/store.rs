use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, named_params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::schedule::{Paused, Schedule, Target, Work};
use crate::times::When;

#[cfg(test)]
mod tests;

fn as_json(value: &impl Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(value).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

fn json_or_none(value: Option<&impl Serialize>) -> rusqlite::Result<Option<String>> {
    value.map(as_json).transpose()
}

fn from_json<T: DeserializeOwned>(row: &Row, column: &str) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = row.get(column)?;
    let read = |text: String| {
        serde_json::from_str(&text).map_err(|e| {
            let at = row.as_ref().column_index(column).unwrap_or_default();
            rusqlite::Error::FromSqlConversionFailure(at, Type::Text, Box::new(e))
        })
    };
    text.map(read).transpose()
}

fn read(row: &Row) -> rusqlite::Result<Schedule> {
    let when = match row.get("cron")? {
        Some(cron) => When::Cron(cron),
        None => When::At(row.get("at")?),
    };
    let work = match row.get("session")? {
        Some(session) => Work::Session(session),
        None => Work::Folder {
            cwd: row.get("cwd")?,
            agent_id: row.get("agent_id")?,
            agent_name: row.get("agent_name")?,
            model: row.get("model")?,
        },
    };
    let is_paused: bool = row.get("paused")?;
    let why = row.get("paused_why")?;
    Ok(Schedule {
        id: row.get("id")?,
        name: row.get("name")?,
        task: row.get("task")?,
        when,
        target: Target {
            machine: row.get("machine")?,
            machine_name: row.get("machine_name")?,
            work,
        },
        script: from_json(row, "script")?,
        script_minutes: row.get("script_minutes")?,
        checked_until: row.get("checked_until")?,
        paused: is_paused.then_some(Paused { why }),
        waiting: from_json(row, "due")?,
        last_check: from_json(row, "last_check")?,
        runs: from_json(row, "last_run")?.unwrap_or_default(),
        last_problem: from_json(row, "last_problem")?,
    })
}

pub(crate) fn all(conn: &Connection) -> rusqlite::Result<Vec<Schedule>> {
    let mut stmt = conn.prepare("SELECT * FROM schedules ORDER BY id")?;
    stmt.query_map([], read)?.collect()
}

pub(crate) fn one(conn: &Connection, id: &str) -> rusqlite::Result<Option<Schedule>> {
    let sql = "SELECT * FROM schedules WHERE id = ?1";
    conn.query_row(sql, [id], read).optional()
}

pub(crate) fn write(conn: &Connection, schedule: &Schedule) -> rusqlite::Result<()> {
    let (cron, at) = match &schedule.when {
        When::Cron(cron) => (Some(cron), None),
        When::At(at) => (None, Some(at)),
    };
    let target = &schedule.target;
    let (session, folder) = match &target.work {
        Work::Session(session) => (Some(session), None),
        Work::Folder {
            cwd,
            agent_id,
            agent_name,
            model,
        } => (None, Some((cwd, agent_id, agent_name, model))),
    };
    let paused = schedule.paused.as_ref();
    conn.execute(
        "INSERT OR REPLACE INTO schedules
             (id, name, task, cron, at, machine, machine_name, session, cwd, agent_id, agent_name,
              model, script, script_minutes, checked_until, paused, paused_why, due, last_check,
              last_run, last_problem)
         VALUES
             (:id, :name, :task, :cron, :at, :machine, :machine_name, :session, :cwd, :agent_id,
              :agent_name, :model, :script, :script_minutes, :checked_until, :paused, :paused_why,
              :due, :last_check, :last_run, :last_problem)",
        named_params! {
            ":id": schedule.id,
            ":name": schedule.name,
            ":task": schedule.task,
            ":cron": cron,
            ":at": at,
            ":machine": target.machine,
            ":machine_name": target.machine_name,
            ":session": session,
            ":cwd": folder.map(|(cwd, ..)| cwd),
            ":agent_id": folder.map(|(_, id, ..)| id),
            ":agent_name": folder.map(|(_, _, name, _)| name),
            ":model": folder.and_then(|(.., model)| model.as_ref()),
            ":script": json_or_none(schedule.script.as_ref())?,
            ":script_minutes": schedule.script_minutes,
            ":checked_until": schedule.checked_until,
            ":paused": paused.is_some(),
            ":paused_why": paused.and_then(|paused| paused.why.as_ref()),
            ":due": json_or_none(schedule.waiting.as_ref())?,
            ":last_check": json_or_none(schedule.last_check.as_ref())?,
            ":last_run": as_json(&schedule.runs)?,
            ":last_problem": json_or_none(schedule.last_problem.as_ref())?,
        },
    )?;
    Ok(())
}

pub(crate) fn remove(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM schedules WHERE id = ?1", [id])?;
    Ok(())
}
