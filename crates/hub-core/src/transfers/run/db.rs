//! The rows of a transfer the engine reads and writes: `transfers`, `transfer_items` and
//! `transfer_discards` (migration 0019).

use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::files::transfer::TransferKind;
use crate::files::transfer::target::OnConflict;
use crate::machines::MachineId;
use crate::server::Db;

/// What the engine needs of a `transfers` row.
#[derive(Debug, Clone)]
pub(super) struct TransferRow {
    pub is_move: bool,
    pub from: MachineId,
    pub to: MachineId,
    pub dest: String,
    /// `delete` or `keep`, for a move whose top has no trash.
    pub no_trash: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemState {
    Todo,
    Started,
    Finishing,
    Placed,
    Done,
    Failed,
}

impl ItemState {
    fn parse(raw: &str) -> ItemState {
        match raw {
            "started" => ItemState::Started,
            "finishing" => ItemState::Finishing,
            "placed" => ItemState::Placed,
            "done" => ItemState::Done,
            "failed" => ItemState::Failed,
            _ => ItemState::Todo,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            ItemState::Todo => "todo",
            ItemState::Started => "started",
            ItemState::Finishing => "finishing",
            ItemState::Placed => "placed",
            ItemState::Done => "done",
            ItemState::Failed => "failed",
        }
    }

    /// Whether it counts as done with in the progress: at Y (its original may still go), or
    /// ended.
    pub(super) fn counted(self) -> bool {
        matches!(
            self,
            ItemState::Placed | ItemState::Done | ItemState::Failed
        )
    }

    /// Whether nothing more is done with the item.
    pub(super) fn ended(self) -> bool {
        matches!(self, ItemState::Done | ItemState::Failed)
    }
}

/// A `transfer_items` row.
#[derive(Debug, Clone)]
pub(super) struct ItemRow {
    pub seq: u64,
    pub top: String,
    pub rel: String,
    pub kind: Option<TransferKind>,
    pub size: u64,
    pub mtime: Option<i64>,
    pub mode: Option<u32>,
    pub target: Option<String>,
    pub dest_rel: String,
    pub answer: OnConflict,
    pub state: ItemState,
    pub entry: Option<String>,
    pub trash: Option<bool>,
}

fn answer_of(raw: &str) -> OnConflict {
    match raw {
        "replace" => OnConflict::Replace,
        "keep" => OnConflict::Keep,
        _ => OnConflict::Fail,
    }
}

/// The transfer `t` and its items in the plan's order; `None` when there is no such transfer.
pub(super) async fn load(db: &Db, t: &str) -> Result<Option<(TransferRow, Vec<ItemRow>)>, String> {
    let t = t.to_string();
    db.call(move |c| {
        let row = c
            .query_row(
                "SELECT op, from_machine, to_machine, dest, no_trash FROM transfers WHERE id = ?1",
                [&t],
                |r| {
                    Ok(TransferRow {
                        is_move: r.get::<_, String>(0)? == "move",
                        from: r.get(1)?,
                        to: r.get(2)?,
                        dest: r.get(3)?,
                        no_trash: r.get(4)?,
                    })
                },
            )
            .optional()?;
        let Some(row) = row else { return Ok(None) };
        let mut stmt = c.prepare(
            "SELECT seq, top, rel, kind, size, mtime, mode, target, dest_rel, answer, state,
                    entry, trash
             FROM transfer_items WHERE transfer = ?1 ORDER BY seq",
        )?;
        let items = stmt
            .query_map([&t], |r| {
                let kind: Option<String> = r.get(3)?;
                Ok(ItemRow {
                    seq: r.get::<_, i64>(0)? as u64,
                    top: r.get(1)?,
                    rel: r.get(2)?,
                    kind: kind.and_then(|k| serde_json::from_value(Value::String(k)).ok()),
                    size: r.get::<_, Option<i64>>(4)?.unwrap_or(0).max(0) as u64,
                    mtime: r.get(5)?,
                    mode: r.get(6)?,
                    target: r.get(7)?,
                    dest_rel: r.get(8)?,
                    answer: answer_of(&r.get::<_, String>(9)?),
                    state: ItemState::parse(&r.get::<_, String>(10)?),
                    entry: r.get(11)?,
                    trash: r.get(12)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some((row, items)))
    })
    .await
}

/// An item's new state, as one of a batch.
#[derive(Debug, Clone)]
pub(super) struct ItemUpdate {
    pub seq: u64,
    pub state: ItemState,
    /// `{"code", "message"}` when it failed.
    pub error: Option<Value>,
    pub saved_as: Option<String>,
}

/// Writes `updates` in one transaction, with the transfer's progress.
pub(super) async fn write(
    db: &Db,
    t: &str,
    updates: Vec<ItemUpdate>,
    progress: Option<(u64, u64)>,
) -> Result<(), String> {
    let t = t.to_string();
    db.call(move |c| {
        let tx = c.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE transfer_items
                 SET state = ?3, error = ?4, saved_as = COALESCE(?5, saved_as)
                 WHERE transfer = ?1 AND seq = ?2",
            )?;
            for u in &updates {
                stmt.execute(params![
                    t,
                    u.seq as i64,
                    u.state.name(),
                    u.error.as_ref().map(Value::to_string),
                    u.saved_as,
                ])?;
            }
        }
        if let Some((files, bytes)) = progress {
            tx.execute(
                "UPDATE transfers SET done_files = ?2, done_bytes = ?3 WHERE id = ?1",
                params![t, files as i64, bytes as i64],
            )?;
        }
        tx.commit()
    })
    .await
}

/// The transfer's state, and why it waits (`None` clears it).
pub(super) async fn set_state(
    db: &Db,
    t: &str,
    state: &str,
    wait: Option<&Value>,
) -> Result<(), String> {
    let (t, state, wait) = (t.to_string(), state.to_string(), wait.map(Value::to_string));
    db.call(move |c| {
        c.execute(
            "UPDATE transfers SET state = ?2, wait = ?3 WHERE id = ?1",
            params![t, state, wait],
        )
    })
    .await
    .map(|_| ())
}

/// The end of the transfer: its last state and numbers, and when.
pub(super) async fn end(
    db: &Db,
    t: &str,
    state: &str,
    ended: i64,
    failed: u64,
    progress: (u64, u64),
) -> Result<(), String> {
    let (t, state) = (t.to_string(), state.to_string());
    db.call(move |c| {
        c.execute(
            "UPDATE transfers
             SET state = ?2, wait = NULL, ended = ?3, failed = ?4, done_files = ?5, done_bytes = ?6
             WHERE id = ?1",
            params![
                t,
                state,
                ended,
                failed as i64,
                progress.0 as i64,
                progress.1 as i64
            ],
        )
    })
    .await
    .map(|_| ())
}

/// A file found changed: its new size and time are the plan's now, and the transfer's bytes
/// follow, so what is done never counts past them.
pub(super) async fn set_planned(
    db: &Db,
    t: &str,
    seq: u64,
    size: u64,
    mtime: i64,
) -> Result<(), String> {
    let t = t.to_string();
    db.call(move |c| {
        let tx = c.transaction()?;
        // Before the item: the difference is from the size it had.
        tx.execute(
            "UPDATE transfers
             SET bytes = MAX(0, bytes + ?3 - (SELECT COALESCE(size, 0) FROM transfer_items
                                                WHERE transfer = ?1 AND seq = ?2))
             WHERE id = ?1",
            params![t, seq as i64, size as i64],
        )?;
        tx.execute(
            "UPDATE transfer_items SET size = ?3, mtime = ?4 WHERE transfer = ?1 AND seq = ?2",
            params![t, seq as i64, size as i64, mtime],
        )?;
        tx.commit()
    })
    .await
}

/// New `dest_rel`s, and the `saved_as` of the folder whose name changed.
pub(super) async fn set_dest_rels(
    db: &Db,
    t: &str,
    folder: (u64, String),
    rows: Vec<(u64, String)>,
) -> Result<(), String> {
    let t = t.to_string();
    db.call(move |c| {
        let tx = c.transaction()?;
        tx.execute(
            "UPDATE transfer_items SET saved_as = ?3 WHERE transfer = ?1 AND seq = ?2",
            params![t, folder.0 as i64, folder.1],
        )?;
        {
            let mut stmt = tx.prepare(
                "UPDATE transfer_items SET dest_rel = ?3 WHERE transfer = ?1 AND seq = ?2",
            )?;
            for (seq, dest_rel) in &rows {
                stmt.execute(params![t, *seq as i64, dest_rel])?;
            }
        }
        tx.commit()
    })
    .await
}

/// A part left on `machine` to drop once it can be reached.
pub(super) async fn add_discard(
    db: &Db,
    machine: &str,
    id: &str,
    dest: &str,
) -> Result<(), String> {
    let (machine, id, dest) = (machine.to_string(), id.to_string(), dest.to_string());
    db.call(move |c| {
        c.execute(
            "INSERT OR REPLACE INTO transfer_discards (machine, id, dest) VALUES (?1, ?2, ?3)",
            params![machine, id, dest],
        )
    })
    .await
    .map(|_| ())
}

/// The trash item a top's originals go into.
pub(super) async fn set_entry(db: &Db, t: &str, seq: u64, entry: &str) -> Result<(), String> {
    let (t, entry) = (t.to_string(), entry.to_string());
    db.call(move |c| {
        c.execute(
            "UPDATE transfer_items SET entry = ?3 WHERE transfer = ?1 AND seq = ?2",
            params![t, seq as i64, entry],
        )
    })
    .await
    .map(|_| ())
}
