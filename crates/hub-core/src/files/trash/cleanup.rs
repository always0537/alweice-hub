//! Emptying the trash of what is 30 days old, and of orphans (I11): when the core starts and
//! every 6 hours. While the core is not running nothing is cleared; the next start catches up.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::{FILES_DIR, Trash, oldest_kept, remove_item};
use crate::files::manage::protect::trash_roots;

/// How often the cleanup runs after the first time.
const EVERY: Duration = Duration::from_secs(6 * 3600);

/// How old an item in a trash folder must be, by its id, before it counts as an orphan: younger
/// ones may be on their way in, their row written but not yet seen.
const ORPHAN_AFTER_SECS: i64 = 3600;

/// One cleanup at the trash's clock: the rows over 30 days old go with their items, then each
/// of this Hub's trash folders loses the items with no row whose id is over an hour old.
/// Names that are not ids are never touched, and neither is a file's modified time looked at:
/// moving an item into the trash keeps its old one.
pub(crate) async fn cleanup_once(trash: &Trash) -> Result<(), String> {
    let sweep = expire(trash).await?;
    sweep.run(trash).await
}

/// What is left of a cleanup once the rows are gone: deleting the items, which may take long.
pub(crate) struct Sweep {
    expired: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    known: HashSet<String>,
    orphan_before: i64,
}

/// The first part of a cleanup: the rows over 30 days old go, and the list no longer has them.
pub(crate) async fn expire(trash: &Trash) -> Result<Sweep, String> {
    let now = trash.clock.now();
    let oldest = oldest_kept(now);
    let expired = trash
        .db
        .call(move |c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let rows = {
                let mut read = tx.prepare("SELECT id, root FROM trash_items WHERE at < ?1")?;
                read.query_map([oldest], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
            };
            tx.execute("DELETE FROM trash_items WHERE at < ?1", [oldest])?;
            tx.commit()?;
            Ok(rows)
        })
        .await
        .map_err(|e| format!("Could not clear the old trash items: {e}"))?;
    if !expired.is_empty() {
        trash.changed();
    }
    let (roots, known) = trash
        .db
        .call(|c| {
            let roots = trash_roots(c)?;
            let mut stmt = c.prepare("SELECT id FROM trash_items")?;
            let known = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<HashSet<String>>>()?;
            Ok((roots, known))
        })
        .await
        .map_err(|e| format!("Could not read the trash folders: {e}"))?;
    let expired: Vec<PathBuf> = expired
        .into_iter()
        .map(|(id, root)| Path::new(&root).join(FILES_DIR).join(id))
        .collect();
    Ok(Sweep {
        expired,
        roots,
        known,
        orphan_before: (now - ORPHAN_AFTER_SECS).saturating_mul(1000),
    })
}

impl Sweep {
    /// Deletes the expired items, then the orphans. The ids known were read with the rows, so an
    /// item put in since is young and left alone.
    pub(crate) async fn run(self, trash: &Trash) -> Result<(), String> {
        let Sweep {
            expired,
            roots,
            known,
            orphan_before,
        } = self;
        let failed = tokio::task::spawn_blocking(move || {
            let mut failed = Vec::new();
            for path in expired {
                remove_noting(&path, &mut failed);
            }
            for root in roots {
                for path in orphans(&root, &known, orphan_before) {
                    remove_noting(&path, &mut failed);
                }
            }
            failed
        })
        .await
        .map_err(|e| format!("Could not clean the trash folders: {e}"))?;
        for line in failed {
            trash.log.error(&line);
        }
        Ok(())
    }
}

/// The cleanup when the core starts: the rows go before it serves, so the first list is right;
/// the items are deleted in the background, as a big folder or a trash folder on a slow drive
/// must not hold up the start.
pub(crate) async fn at_start(trash: &Arc<Trash>) {
    match expire(trash).await {
        Ok(sweep) => {
            let trash = trash.clone();
            tokio::spawn(async move {
                if let Err(e) = sweep.run(&trash).await {
                    trash.log.error(&e);
                }
            });
        }
        Err(e) => trash.log.error(&e),
    }
}

fn remove_noting(path: &Path, failed: &mut Vec<String>) {
    match remove_item(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => failed.push(format!(
            "Could not delete {} from the trash: {e}",
            path.display()
        )),
    }
}

/// The items in `<root>/files` named by an id that is not in `known` and is older than
/// `before` (unix milliseconds). A trash folder that is not there (a drive taken out) has none.
fn orphans(root: &Path, known: &HashSet<String>, before: i64) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join(FILES_DIR)) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            let Ok(id) = ulid::Ulid::from_string(name) else {
                return false;
            };
            !known.contains(name) && i64::try_from(id.timestamp_ms()).is_ok_and(|ms| ms < before)
        })
        .map(|e| e.path())
        .collect()
}

/// Runs [`cleanup_once`] every 6 hours, the first time 6 hours from now, until the trash is
/// gone.
pub(crate) fn start_cleanup(trash: Weak<Trash>) {
    // Timed from the call, not from when the task first runs.
    let mut every = tokio::time::interval_at(tokio::time::Instant::now() + EVERY, EVERY);
    tokio::spawn(async move {
        loop {
            every.tick().await;
            let Some(trash) = trash.upgrade() else { return };
            if let Err(e) = cleanup_once(&trash).await {
                trash.log.error(&e);
            }
        }
    });
}
