//! Drops what is older than 30 days: the pictures, the files in the drafts folders, and the
//! pictures the user sent to agents (`attachments`). Runs when the core starts and every 6 hours after.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use super::{DRAFTS_DIR, KEEP_MS, oldest_kept};
use crate::agent_mcp::AgentMcp;
use crate::attachments;
use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::log::Log;

/// How often the cleanup runs after the first time.
const EVERY: Duration = Duration::from_secs(6 * 3600);

/// One cleanup at `clock.now()`: deletes the expired pictures, then in each
/// `<data>/drafts/<session>/` every file and symbolic link not changed for 30 days (a link
/// itself, never what it points to; folders below it stay). A drafts folder that is then empty,
/// had not changed for 30 days before and whose session is not in `active` goes too. Then the
/// files in `<data>/attachments/` not used for 30 days.
pub(crate) async fn cleanup_once(
    db: &Db,
    clock: &dyn Clock,
    data_dir: &Path,
    active: &HashSet<String>,
) -> Result<(), String> {
    let now = clock.now();
    let oldest = oldest_kept(now);
    db.call(move |conn| conn.execute("DELETE FROM pictures WHERE created_at < ?1", [oldest]))
        .await
        .map_err(|e| format!("Could not delete the old pictures: {e}"))?;
    let drafts = data_dir.join(DRAFTS_DIR);
    let sent = data_dir.join(attachments::DIR);
    let active = active.clone();
    let cutoff = now - KEEP_MS / 1000;
    tokio::task::spawn_blocking(move || {
        clean_drafts(&drafts, cutoff, &active);
        drop_old_files(&sent, cutoff);
    })
    .await
    .map_err(|e| format!("Could not clean the drafts and attachments folders: {e}"))
}

/// Runs [`cleanup_once`] every 6 hours, the first time 6 hours from now, for the sessions not
/// running then. Ends with the runtime.
pub(crate) fn start_cleanup(
    db: Db,
    clock: Arc<dyn Clock>,
    data_dir: PathBuf,
    agent_mcp: Arc<AgentMcp>,
    log: Log,
) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval_at(tokio::time::Instant::now() + EVERY, EVERY);
        loop {
            every.tick().await;
            let active = agent_mcp.active_sessions();
            if let Err(e) = cleanup_once(&db, &*clock, &data_dir, &active).await {
                log.error(&e);
            }
        }
    });
}

/// The drafts part of a cleanup; what cannot be read or deleted is left as it is.
fn clean_drafts(drafts: &Path, cutoff: i64, active: &HashSet<String>) {
    let Ok(entries) = fs::read_dir(drafts) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        // Before anything in it is deleted, which changes it.
        let dir_old = modified_before(&meta, cutoff);
        drop_old_files(&dir, cutoff);
        let session = entry.file_name().to_string_lossy().into_owned();
        let empty = fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_none());
        if empty && dir_old && !active.contains(&session) {
            let _ = fs::remove_dir(&dir);
        }
    }
}

/// Deletes the files and symbolic links under `dir` (at any depth) not changed since `cutoff`.
/// Links are not followed.
fn drop_old_files(dir: &Path, cutoff: i64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            if modified_before(&meta, cutoff) && fs::remove_file(&path).is_err() {
                // A link to a folder is a directory entry on Windows.
                let _ = fs::remove_dir(&path);
            }
        } else if meta.is_dir() {
            drop_old_files(&path, cutoff);
        } else if modified_before(&meta, cutoff) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Whether the item was last changed before `cutoff` (unix seconds). An unknown time counts as
/// recent.
fn modified_before(meta: &fs::Metadata, cutoff: i64) -> bool {
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let secs = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    };
    secs < cutoff
}
