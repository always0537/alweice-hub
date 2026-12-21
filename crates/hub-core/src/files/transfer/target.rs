//! The target side of a transfer (PRD-39 C1b), on the machine the files arrive at.

use std::sync::Arc;
use std::time::Duration;

use crate::clock::Clock;
use crate::log::Log;
use crate::server::Db;

/// How long a `transfer_placed` row is kept: a transfer is kept at most 7 days (decision 18),
/// and a day more covers a finish sent again at its very end.
const PLACED_KEPT_SECS: i64 = 8 * 24 * 3600;

/// How often the cleanup of `transfer_placed` runs after the first time.
const CLEANUP_EVERY: Duration = Duration::from_secs(6 * 3600);

/// Deletes the `transfer_placed` rows over 8 days old by `clock`; how many went.
pub(crate) async fn cleanup_placed(db: &Db, clock: &dyn Clock) -> Result<usize, String> {
    let before = (clock.now() - PLACED_KEPT_SECS).saturating_mul(1000);
    db.call(move |c| c.execute("DELETE FROM transfer_placed WHERE at < ?1", [before]))
        .await
        .map_err(|e| format!("Could not clear the old placed transfer files: {e}"))
}

/// Runs [`cleanup_placed`] now, then every 6 hours, the first time 6 hours from now.
pub(crate) async fn start_cleanup(db: Db, clock: Arc<dyn Clock>, log: Log) {
    if let Err(e) = cleanup_placed(&db, &*clock).await {
        log.error(&e);
    }
    // Timed from the call, not from when the task first runs.
    let mut every =
        tokio::time::interval_at(tokio::time::Instant::now() + CLEANUP_EVERY, CLEANUP_EVERY);
    tokio::spawn(async move {
        loop {
            every.tick().await;
            if let Err(e) = cleanup_placed(&db, &*clock).await {
                log.error(&e);
            }
        }
    });
}

#[cfg(test)]
mod tests;
