//! The marketplaces the user added: their rows in `plugin_marketplaces`, and the jobs that
//! change them (see [`super::service`]).

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hub_base::ids::new_hex_id;
use hub_folders::probe::GIT_NOT_FOUND;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use super::address::Address;
use super::checks;
use super::git;
use super::list::Checked;
use super::market::{MarketError, Marketplace, Rev, read_marketplace};
use super::package;
use super::service::{self, Failure, Inner, NotSwapped, Refused, Run, move_folder, remove_folder};

#[derive(Clone)]
pub(super) struct Row {
    pub id: String,
    pub name: String,
    pub url: String,
    pub commit: String,
    /// Unix seconds of the last download or check that worked.
    pub refreshed_at: i64,
    /// Whether it is checked, and its plugins updated, without being asked.
    pub auto_update: bool,
}

/// Every marketplace, in the order they were added.
pub(super) fn rows(c: &Connection) -> rusqlite::Result<Vec<Row>> {
    c.prepare(
        "SELECT id, name, url, commit_id, refreshed_at, auto_update FROM plugin_marketplaces
         ORDER BY added_at, rowid",
    )?
    .query_map([], |r| {
        Ok(Row {
            id: r.get(0)?,
            name: r.get(1)?,
            url: r.get(2)?,
            commit: r.get(3)?,
            refreshed_at: r.get(4)?,
            auto_update: r.get(5)?,
        })
    })?
    .collect()
}

/// Whether the marketplace `id` updates itself; not when it is gone.
pub(super) fn is_auto_update(c: &Connection, id: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM plugin_marketplaces WHERE id = ?1 AND auto_update = 1)";
    c.query_row(sql, [id], |r| r.get(0))
}

/// Sets whether the marketplace `id` updates itself; whether that changed anything. Turned off, what
/// [`super::notices`] keeps of its failures is forgotten.
pub(super) fn set_auto_update(c: &Connection, id: &str, on: bool) -> rusqlite::Result<bool> {
    let changed = c.execute(
        "UPDATE plugin_marketplaces
         SET auto_update = ?2,
             failing_since = CASE WHEN ?2 THEN failing_since END,
             told = CASE WHEN ?2 THEN told ELSE '[]' END
         WHERE id = ?1 AND auto_update <> ?2",
        params![id, on],
    )?;
    Ok(changed > 0)
}

/// What was found in the plugins kept outside their marketplace's repository, by the id of the
/// marketplace and the plugin's name; only where the marketplace is still at the same commit.
pub(super) fn checks(
    c: &Connection,
) -> rusqlite::Result<HashMap<String, HashMap<String, Checked>>> {
    let mut rows = c.prepare(
        "SELECT c.marketplace_id, c.plugin, c.result
         FROM plugin_checks c
         JOIN plugin_marketplaces m ON m.id = c.marketplace_id AND m.commit_id = c.commit_id",
    )?;
    let mut rows = rows.query([])?;
    let mut found: HashMap<_, HashMap<_, _>> = HashMap::new();
    while let Some(row) = rows.next()? {
        // One that makes no sense is as good as none: installing looks again.
        if let Ok(checked) = serde_json::from_str(&row.get::<_, String>(2)?) {
            found
                .entry(row.get(0)?)
                .or_default()
                .insert(row.get(1)?, checked);
        }
    }
    Ok(found)
}

/// What was found in the plugins of the marketplace `id`, at whatever commit that was.
fn all_checks(c: &Connection, id: &str) -> rusqlite::Result<HashMap<String, Checked>> {
    let mut rows =
        c.prepare("SELECT plugin, result FROM plugin_checks WHERE marketplace_id = ?1")?;
    let read = |r: &rusqlite::Row| Ok((r.get(0)?, r.get::<_, String>(1)?));
    let mut found = HashMap::new();
    for row in rows.query_map([id], read)? {
        let (plugin, result) = row?;
        if let Ok(checked) = serde_json::from_str(&result) {
            found.insert(plugin, checked);
        }
    }
    Ok(found)
}

/// Keeps what was found in `plugin`, downloaded for the marketplace `id` at its commit `commit`.
pub(super) fn keep_check(
    c: &Connection,
    id: &str,
    plugin: &str,
    commit: &str,
    found: &Checked,
) -> rusqlite::Result<()> {
    let result = serde_json::to_string(found)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    c.execute(
        "INSERT OR REPLACE INTO plugin_checks (marketplace_id, plugin, commit_id, result)
         VALUES (?1, ?2, ?3, ?4)",
        params![id, plugin, commit, result],
    )?;
    Ok(())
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

/// What git downloads the marketplace `id` from, and the commit it is at.
pub(super) fn address_and_commit(
    c: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    c.query_row(
        "SELECT url, commit_id FROM plugin_marketplaces WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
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

/// Notes that the marketplace `id` was checked and is as new as can be at `commit`; `false` when it
/// is not at that any more, or is gone.
pub(super) fn note_checked(
    c: &Connection,
    id: &str,
    commit: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    let changed = c.execute(
        "UPDATE plugin_marketplaces SET refreshed_at = ?3 WHERE id = ?1 AND commit_id = ?2",
        params![id, commit, now],
    )?;
    Ok(changed > 0)
}

fn download_failed(message: String) -> Failure {
    Failure::new("DOWNLOAD_FAILED", &message)
}

fn git_of(inner: &Inner) -> Result<&Path, Failure> {
    let git = inner.settings.git.as_deref();
    git.ok_or_else(|| download_failed(GIT_NOT_FOUND.to_string()))
}

/// See [`git::newest`].
pub(super) async fn newest(
    inner: &Inner,
    url: &str,
    rev: Option<&Rev>,
    work: &Path,
) -> Result<Option<String>, Failure> {
    let asked = git::newest(git_of(inner)?, url, rev, work).await;
    asked.map_err(download_failed)
}

/// Downloads the repository at `url` to `dir`, a new folder in `work`; the commit.
pub(super) async fn download(
    inner: &Inner,
    url: &str,
    rev: Option<&Rev>,
    dir: &Path,
    work: &Path,
) -> Result<String, Failure> {
    let done = git::download(git_of(inner)?, url, rev, dir, work).await;
    done.map_err(download_failed)
}

/// A marketplace that was downloaded and is not in its place yet.
pub(super) struct Fetched {
    dir: PathBuf,
    /// A free name beside it.
    old: PathBuf,
    commit: String,
    marketplace: Marketplace,
}

/// Downloads the marketplace at `url` to a new folder in `work`.
pub(super) async fn fetch(inner: &Inner, url: &str, work: &Path) -> Result<Fetched, Failure> {
    let dir = work.join("new");
    let commit = download(inner, url, None, &dir, work).await?;
    let there = dir.clone();
    let read = inner.blocking(move || read_marketplace(&there)).await?;
    let marketplace = read.map_err(|e| {
        let code = match e {
            MarketError::Missing => "NOT_A_MARKETPLACE",
            MarketError::Invalid(_) => "BAD_MARKETPLACE",
        };
        Failure::new(code, &why_not_read(e))
    })?;
    Ok(Fetched {
        dir,
        old: work.join("old"),
        commit,
        marketplace,
    })
}

pub(super) fn why_not_read(e: MarketError) -> String {
    match e {
        MarketError::Missing => "There is no .claude-plugin/marketplace.json.".to_string(),
        MarketError::Invalid(why) => why,
    }
}

/// The job that adds the marketplace at `address`.
pub(super) async fn add(run: &Run, address: &Address) -> Result<(), Failure> {
    let inner = &run.inner;
    let Fetched {
        dir: from,
        commit,
        marketplace: Marketplace { name, .. },
        ..
    } = fetch(inner, &address.url, &run.work).await?;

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
    let new = fetch(inner, &url, &run.work).await?;
    replace(inner, id, new, None, &run.changed).await
}

/// Puts `new` in the place of the marketplace `id`, and sets `changed`. A check says which commit
/// it was `at` when it started to download, and changes nothing when that is not so any more, or
/// the marketplace is gone; a refresh has `None`.
pub(super) async fn replace(
    inner: &Arc<Inner>,
    id: &str,
    new: Fetched,
    at: Option<String>,
    changed: &Arc<AtomicBool>,
) -> Result<(), Failure> {
    let shelf = inner.write_shelf().await;
    let (id, changed, replacer) = (id.to_string(), changed.clone(), inner.clone());
    let swapped = inner.blocking(move || {
        let _shelf = shelf;
        let db = &replacer.settings.db;
        let now = replacer.settings.clock.now();
        if let Some(at) = &at {
            let there = db.call_blocking(|c| address_and_commit(c, &id))?;
            if there.is_none_or(|(_, commit)| commit != *at) {
                return Ok(());
            }
        }
        let current = replacer.marketplaces().join(&id);
        let mut before = HashMap::new();
        swap(&new.dir, &current, &new.old, || {
            db.call_blocking(|c| {
                let tx = c.transaction()?;
                before = all_checks(&tx, &id)?;
                tx.execute(
                    "UPDATE plugin_marketplaces SET commit_id = ?2, refreshed_at = ?3
                     WHERE id = ?1",
                    params![id, new.commit, now],
                )?;
                // Also at the same commit: the repositories its plugins are kept in can have
                // changed.
                tx.execute("DELETE FROM plugin_checks WHERE marketplace_id = ?1", [&id])?;
                tx.commit()
            })
            .map(|()| changed.store(true, Ordering::SeqCst))
        })?;
        checks::downloaded(&replacer, &id, before, at.is_none())
    });
    swapped.await?.map_err(|e: String| inner.internal(e))
}

/// [`service::swap`] for a marketplace's folder. Blocks.
fn swap(
    new: &Path,
    current: &Path,
    old: &Path,
    keep: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    service::swap(new, current, old, &move_folder, keep).map_err(|e| match e {
        NotSwapped::Old(e) | NotSwapped::New(e) => format!("cannot replace a marketplace: {e}"),
        NotSwapped::Keep(why) => why,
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
