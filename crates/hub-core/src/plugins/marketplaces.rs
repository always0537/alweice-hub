//! The marketplaces the user added: their rows in `plugin_marketplaces`, and the jobs that
//! change them (see [`super::service`]).

use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

use rusqlite::{Connection, ErrorCode, params};

use super::address::Address;
use super::git;
use super::market::{MarketError, Marketplace, read_marketplace};
use super::service::{Failure, Run, move_folder, remove_folder};
use crate::folders::probe::GIT_NOT_FOUND;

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
