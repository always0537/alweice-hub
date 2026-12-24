//! The marketplaces the user added: their rows in `plugin_marketplaces`, and the jobs that
//! change them (see [`super::service`]).

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::Ordering;

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use super::address::Address;
use super::git;
use super::market::{MarketError, Marketplace, read_marketplace};
use super::package;
use super::service::{Failure, Inner, Refused, Run, move_folder, remove_folder};
use crate::folders::probe::GIT_NOT_FOUND;
use crate::ids::new_hex_id;

pub(super) fn ids(c: &Connection) -> rusqlite::Result<Vec<String>> {
    c.prepare("SELECT id FROM plugin_marketplaces")?
        .query_map([], |r| r.get(0))?
        .collect()
}

/// Whether the marketplace is there, by the `key` of its address.
pub(super) fn has_key(c: &Connection, key: &str) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS (SELECT 1 FROM plugin_marketplaces WHERE url_key = ?1)",
        [key],
        |r| r.get(0),
    )
}

/// What git downloads the marketplace `id` from; `None` when it is not there.
pub(super) fn url(c: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    c.query_row(
        "SELECT url FROM plugin_marketplaces WHERE id = ?1",
        [id],
        |r| r.get(0),
    )
    .optional()
}

fn has_name(c: &Connection, name: &str) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS (SELECT 1 FROM plugin_marketplaces WHERE name = ?1)",
        [name],
        |r| r.get(0),
    )
}

/// `false` when its name or address is taken.
fn insert(
    c: &Connection,
    id: &str,
    name: &str,
    address: &Address,
    commit: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    let added = c.execute(
        "INSERT INTO plugin_marketplaces
             (id, name, url, url_key, commit_id, refreshed_at, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![id, name, address.url, address.key, commit, now],
    );
    match added {
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => {
            Ok(false)
        }
        added => added.map(|_| true),
    }
}

fn already_added(name: &str) -> Failure {
    let message = format!("A marketplace called {name} is already added.");
    Failure::new("ALREADY_ADDED", &message)
}

/// Downloads the marketplace at `url` to `dir`; its commit and what it offers.
async fn fetch(run: &Run, url: &str, dir: &Path) -> Result<(String, Marketplace), Failure> {
    let failed = |message: String| Failure::new("DOWNLOAD_FAILED", &message);
    let git = run.inner.settings.git.as_deref();
    let git = git.ok_or_else(|| failed(GIT_NOT_FOUND.to_string()))?;
    let commit = git::download(git, url, None, dir, &run.work)
        .await
        .map_err(failed)?;
    let dir = dir.to_path_buf();
    let read = run.inner.blocking(move || read_marketplace(&dir)).await?;
    let marketplace = read.map_err(|e| match e {
        MarketError::Missing => Failure::new(
            "NOT_A_MARKETPLACE",
            "This repository has no .claude-plugin/marketplace.json.",
        ),
        MarketError::Invalid(why) => Failure::new("BAD_MARKETPLACE", &why),
    })?;
    Ok((commit, marketplace))
}

/// The job that adds the marketplace at `address`.
pub(super) async fn add(run: &Run, address: &Address) -> Result<(), Failure> {
    let inner = &run.inner;
    let from = run.work.join("new");
    let (commit, Marketplace { name, .. }) = fetch(run, &address.url, &from).await?;

    let shelf = inner.write_shelf().await;
    let id = ulid::Ulid::new().to_string();
    let folders = inner.marketplaces();
    let db = inner.settings.db.clone();
    let now = inner.settings.clock.now();
    let address = address.clone();
    let changed = run.changed.clone();
    let added = inner.blocking(move || {
        let _shelf = shelf;
        let taken = name.clone();
        if db.call_blocking(move |c| has_name(c, &taken))? {
            return Ok(Err(already_added(&name)));
        }
        let to = folders.join(&id);
        fs::create_dir_all(&folders)
            .and_then(|()| move_folder(&from, &to))
            .map_err(|e| format!("cannot move a marketplace to its place: {e}"))?;
        let row_name = name.clone();
        match db.call_blocking(move |c| insert(c, &id, &row_name, &address, &commit, now)) {
            Ok(true) => {
                changed.store(true, Ordering::SeqCst);
                Ok(Ok(()))
            }
            not_added => {
                // Left for the next start when it cannot be deleted.
                let _ = remove_folder(&to);
                not_added.map(|_| Err(already_added(&name)))
            }
        }
    });
    added.await?.map_err(|e: String| inner.internal(e))?
}

/// The job that downloads the marketplace `id` again. It keeps its name, also when the
/// repository has another one now.
pub(super) async fn refresh(run: &Run, id: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    let row = id.to_string();
    let url = inner.settings.db.call(move |c| url(c, &row)).await;
    let Some(url) = url.map_err(|e| inner.internal(e))? else {
        // Removed just before the job was made.
        return Ok(());
    };
    let new = run.work.join("new");
    let (commit, _) = fetch(run, &url, &new).await?;

    let shelf = inner.write_shelf().await;
    let current = inner.marketplaces().join(id);
    let old = run.work.join("old");
    let db = inner.settings.db.clone();
    let now = inner.settings.clock.now();
    let id = id.to_string();
    let changed = run.changed.clone();
    let swapped = inner.blocking(move || {
        let _shelf = shelf;
        swap(&new, &current, &old, || {
            db.call_blocking(|c| {
                c.execute(
                    "UPDATE plugin_marketplaces SET commit_id = ?2, refreshed_at = ?3
                     WHERE id = ?1",
                    params![id, commit, now],
                )
            })
            .map(|_| changed.store(true, Ordering::SeqCst))
        })
    });
    swapped.await?.map_err(|e| inner.internal(e))
}

/// Puts the folder `new` in the place of `current`, which goes to `old`, and then calls `keep`.
/// After an error `current` is as it was. Blocks.
fn swap(
    new: &Path,
    current: &Path,
    old: &Path,
    keep: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let failed = |e: io::Error| format!("cannot replace a marketplace: {e}");
    // Someone may have deleted it: then this puts it back.
    let is_there = fs::symlink_metadata(current).is_ok();
    if is_there {
        move_folder(current, old).map_err(failed)?;
    }
    let placed = move_folder(new, current).map_err(failed);
    let is_placed = placed.is_ok();
    placed.and_then(|()| keep()).inspect_err(|_| {
        if is_placed {
            let _ = move_folder(current, new);
        }
        if is_there {
            let _ = move_folder(old, current);
        }
    })
}

/// Removes the marketplace `id`, unless a plugin of it is installed. Blocks.
pub(super) fn remove(inner: &Inner, id: &str) -> Result<(), Refused> {
    let db = &inner.settings.db;
    if db
        .call_blocking(|c| url(c, id))
        .map_err(Refused::Internal)?
        .is_none()
    {
        return Err(Refused::NotFound);
    }
    let mut installed: Vec<String> = package::installed(&inner.store())
        .into_iter()
        .filter(|plugin| plugin.marker.marketplace == id)
        .map(|plugin| plugin.marker.plugin)
        .collect();
    if !installed.is_empty() {
        installed.sort();
        return Err(Refused::Installed(installed));
    }

    let failed = |e: io::Error| Refused::Internal(format!("cannot remove a marketplace: {e}"));
    let folder = inner.marketplaces().join(id);
    let gone = inner.work().join(new_hex_id());
    let is_there = fs::symlink_metadata(&folder).is_ok();
    if is_there {
        fs::create_dir_all(inner.work()).map_err(failed)?;
        move_folder(&folder, &gone).map_err(failed)?;
    }
    db.call_blocking(|c| c.execute("DELETE FROM plugin_marketplaces WHERE id = ?1", [id]))
        .map_err(|e| {
            if is_there {
                let _ = move_folder(&gone, &folder);
            }
            Refused::Internal(e)
        })?;
    // Left for the next start when it cannot be deleted.
    let _ = remove_folder(&gone);
    Ok(())
}

#[cfg(test)]
mod tests;
