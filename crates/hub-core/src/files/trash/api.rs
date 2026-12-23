//! Recently deleted: the list (I8), putting items back (I9), and deleting them for good (I10).

use std::collections::HashMap;
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{Value, json};

use super::merge::merge_move;
use super::{FILES_DIR, Trash, oldest_kept, remove_item, string_list};
use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::manage::conflicts::{self, Answer, Conflict, Incoming, parse_answers};
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::place::{EntryKind, walk_no_follow};
use crate::server::AppState;

pub(crate) const LIST_PATH: &str = "/api/files/trash";
pub(crate) const RESTORE_PATH: &str = "/api/files/trash/restore";
pub(crate) const FOREVER_PATH: &str = "/api/files/trash/delete";
pub(crate) const EMPTY_PATH: &str = "/api/files/trash/empty";

fn answer<T: serde::Serialize>(result: Result<T, ApiError>) -> Response {
    match result {
        Ok(body) => Json(body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `GET /api/files/trash`: `{"items": [...]}`, newest first, only what is under 30 days old.
pub(crate) async fn list(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    answer(list_items(&state, auth.as_deref(), &headers).await)
}

async fn list_items(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
) -> Result<Value, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let oldest = oldest_kept(state.config.clock.now());
    let items = state
        .files
        .trash
        .db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT id, name, original, kind, size, at, reason FROM trash_items
                 WHERE at >= ?1 ORDER BY at DESC, id DESC",
            )?;
            stmt.query_map([oldest], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "original": r.get::<_, String>(2)?,
                    "kind": r.get::<_, String>(3)?,
                    "size": r.get::<_, Option<i64>>(4)?,
                    "at": r.get::<_, i64>(5)?,
                    "reason": r.get::<_, String>(6)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<Value>>>()
        })
        .await
        .map_err(|e| state.internal("list the trash", e))?;
    Ok(json!({ "items": items }))
}

/// One item of the trash as the index has it.
#[derive(Debug, Clone)]
struct Item {
    id: String,
    /// Where it is now: `<root>/files/<id>`.
    at: PathBuf,
    original: PathBuf,
    name: String,
}

/// The items not yet 30 days old among `ids`, by id.
async fn load(trash: &Trash, ids: Vec<String>) -> Result<HashMap<String, Item>, String> {
    let oldest = oldest_kept(trash.clock.now());
    trash
        .db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT root, original, name FROM trash_items WHERE id = ?1 AND at >= ?2",
            )?;
            let mut found = HashMap::new();
            for id in ids {
                let row = stmt.query_row(rusqlite::params![id, oldest], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                });
                match row {
                    Ok((root, original, name)) => {
                        let at = Path::new(&root).join(FILES_DIR).join(&id);
                        found.insert(
                            id.clone(),
                            Item {
                                id,
                                at,
                                original: PathBuf::from(original),
                                name,
                            },
                        );
                    }
                    Err(rusqlite::Error::QueryReturnedNoRows) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(found)
        })
        .await
}

/// What clashes with `item` where it goes back, each `rel` under the item (`""` for itself).
fn conflicts_of(item: &Item) -> Vec<Conflict> {
    let Some(parent) = item.original.parent() else {
        return Vec::new();
    };
    if fs::symlink_metadata(&item.at).is_err() || !parent.is_dir() {
        return Vec::new();
    }
    let incoming: Vec<Incoming> = walk_no_follow(&item.at)
        .filter_map(Result::ok)
        .map(|e| Incoming {
            rel: if e.rel.is_empty() {
                item.name.clone()
            } else {
                format!("{}/{}", item.name, e.rel)
            },
            is_dir: e.kind == EntryKind::Dir,
        })
        .collect();
    conflicts::find(parent, &incoming)
        .into_iter()
        .map(|mut c| {
            c.rel = match c.rel.strip_prefix(item.name.as_str()) {
                Some(rest) => rest.trim_start_matches('/').to_string(),
                None => c.rel,
            };
            c
        })
        .collect()
}

/// `POST /api/files/trash/restore` with `{"ids": [...], "answers": {...}}`. Without `answers`,
/// any conflict answers `{"conflicts": [...]}` and nothing is restored; otherwise
/// `{"items": [...]}`, one per id restored in whole or in part or failed (an id whose top item
/// was skipped is left out).
pub(crate) async fn restore(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    answer(restore_items(&state, auth.as_deref(), &headers, body).await)
}

async fn restore_items(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Value, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let body = crate::body::object(body)?;
    let ids: Vec<String> = string_list(&body, "ids")?
        .into_iter()
        .map(str::to_string)
        .collect();
    let answers = body.get("answers").map(parse_answers).transpose()?;
    let trash = &state.files.trash;
    let found = load(trash, ids.clone())
        .await
        .map_err(|e| state.internal("read the trash", e))?;
    let items: Vec<Item> = ids.iter().filter_map(|id| found.get(id).cloned()).collect();
    let conflicts: HashMap<String, Vec<Conflict>> = tokio::task::spawn_blocking(move || {
        items
            .iter()
            .map(|item| (item.id.clone(), conflicts_of(item)))
            .collect()
    })
    .await
    .map_err(|e| state.internal("restore items", e))?;

    let Some(answers) = answers else {
        let listed: Vec<Value> = ids
            .iter()
            .filter_map(|id| conflicts.get(id).map(|c| (id, c)))
            .flat_map(|(id, found)| {
                found.iter().map(move |c| {
                    json!({"id": id, "rel": c.rel, "existing": c.existing, "incoming": c.incoming})
                })
            })
            .collect();
        if !listed.is_empty() {
            return Ok(json!({ "conflicts": listed }));
        }
        let items = restore_all(trash, &ids, &found, &conflicts, &HashMap::new()).await;
        return Ok(json!({ "items": items }));
    };
    let items = restore_all(trash, &ids, &found, &conflicts, &answers).await;
    Ok(json!({ "items": items }))
}

async fn restore_all(
    trash: &Trash,
    ids: &[String],
    found: &HashMap<String, Item>,
    conflicts: &HashMap<String, Vec<Conflict>>,
    answers: &HashMap<String, Answer>,
) -> Vec<Value> {
    let mut results = Vec::new();
    let mut changed = false;
    for id in ids {
        let Some(item) = found.get(id) else {
            results.push(json!({"id": id, "error": ItemError::gone().to_json()}));
            continue;
        };
        // Each conflict found now, by its path under the item; one not answered is skipped.
        let mine: HashMap<String, Answer> = conflicts
            .get(id)
            .into_iter()
            .flatten()
            .map(|c| {
                let key = if c.rel.is_empty() {
                    id.clone()
                } else {
                    format!("{id}/{}", c.rel)
                };
                let chosen = answers.get(&key).copied().unwrap_or(Answer::Skip);
                (c.rel.clone(), chosen)
            })
            .collect();
        match restore_one(trash, item, &mine).await {
            Restored::Whole(path) => {
                changed = true;
                results.push(json!({"id": id, "path": path.to_string_lossy()}));
            }
            Restored::Part(path) => {
                changed = true;
                results.push(json!({"id": id, "path": path.to_string_lossy(), "partial": true}));
            }
            Restored::Skipped => {}
            Restored::Failed(e) => results.push(json!({"id": id, "error": e.to_json()})),
        }
    }
    if changed {
        trash.changed();
    }
    results
}

enum Restored {
    Whole(PathBuf),
    /// Some of it is back, the rest stays in the trash.
    Part(PathBuf),
    Skipped,
    Failed(ItemError),
}

async fn restore_one(trash: &Trash, item: &Item, answers: &HashMap<String, Answer>) -> Restored {
    let (at, original) = (item.at.clone(), item.original.clone());
    let ready = tokio::task::spawn_blocking(move || {
        fs::symlink_metadata(&at).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ItemError::gone(),
            _ => ItemError::from_io(&e),
        })?;
        match original.parent() {
            Some(parent) => fs::create_dir_all(parent).map_err(|e| ItemError::from_io(&e)),
            None => Err(ItemError::new(ItemCode::Failed, "This item has no folder.")),
        }
    })
    .await
    .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))
    .and_then(|r| r);
    if let Err(e) = ready {
        return Restored::Failed(e);
    }
    let summary = merge_move(&item.at, &item.original, answers, trash, &mut |_| {
        ControlFlow::Continue(())
    })
    .await;
    if summary.moved_all {
        let id = item.id.clone();
        if let Err(e) = trash
            .db
            .call(move |c| c.execute("DELETE FROM trash_items WHERE id = ?1", [id]))
            .await
        {
            trash.log.error(&format!(
                "Could not take a restored item off the trash: {e}"
            ));
        }
        return Restored::Whole(summary.top_dest.unwrap_or_else(|| item.original.clone()));
    }
    if let Some((_, e)) = summary.errors.iter().find(|(rel, _)| rel.is_empty()) {
        return Restored::Failed(e.clone());
    }
    match summary.top_dest {
        None => Restored::Skipped,
        Some(path) => {
            trash.count_size(&item.id, item.at.clone());
            Restored::Part(path)
        }
    }
}

/// `POST /api/files/trash/delete` with `{"ids": [...]}`: `200 {}`. The rows go at once, the
/// items in the background; an id not in the trash is not an error.
pub(crate) async fn delete_forever(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    answer(forever(&state, auth.as_deref(), &headers, body, false).await)
}

/// `POST /api/files/trash/empty`: `200 {}`. Everything in the index goes, expired or not.
pub(crate) async fn empty(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    answer(forever(&state, auth.as_deref(), &headers, body, true).await)
}

async fn forever(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
    all: bool,
) -> Result<Value, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let body = crate::body::object(body)?;
    let ids: Option<Vec<String>> = if all {
        None
    } else {
        Some(
            string_list(&body, "ids")?
                .into_iter()
                .map(str::to_string)
                .collect(),
        )
    };
    let trash = &state.files.trash;
    let gone = trash
        .db
        .call(move |c| take_rows(c, ids.as_deref()))
        .await
        .map_err(|e| state.internal("delete from the trash", e))?;
    if !gone.is_empty() {
        trash.changed();
        remove_in_background(trash, gone);
    }
    Ok(json!({}))
}

/// Deletes the rows of `ids` (all rows when `None`) and returns where their items are.
fn take_rows(
    c: &mut rusqlite::Connection,
    ids: Option<&[String]>,
) -> rusqlite::Result<Vec<PathBuf>> {
    use rusqlite::OptionalExtension;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let rows: Vec<(String, String)> = match ids {
        None => {
            let mut read = tx.prepare("SELECT id, root FROM trash_items")?;
            read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        }
        Some(ids) => {
            let mut read = tx.prepare("SELECT root FROM trash_items WHERE id = ?1")?;
            let mut rows = Vec::new();
            for id in ids {
                if let Some(root) = read.query_row([id], |r| r.get(0)).optional()? {
                    rows.push((id.clone(), root));
                }
            }
            rows
        }
    };
    {
        let mut delete = tx.prepare("DELETE FROM trash_items WHERE id = ?1")?;
        for (id, _) in &rows {
            delete.execute([id])?;
        }
    }
    tx.commit()?;
    Ok(rows
        .into_iter()
        .map(|(id, root)| Path::new(&root).join(FILES_DIR).join(id))
        .collect())
}

/// Deletes the items at `paths` off the request; what cannot be deleted is left to the orphan
/// cleanup.
pub(crate) fn remove_in_background(trash: &Trash, paths: Vec<PathBuf>) {
    let log = trash.log.clone();
    tokio::task::spawn_blocking(move || {
        for path in paths {
            match remove_item(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => log.error(&format!(
                    "Could not delete {} from the trash: {e}",
                    path.display()
                )),
            }
        }
    });
}
