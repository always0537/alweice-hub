//! Looking for newer versions in the background (PRD-55): when a page asks for it, every
//! marketplace nobody has downloaded for a day is downloaded again. No agent is asked, and no
//! plugin changes.
//!
//! The checks are no jobs ([`super::service`]): one that hangs must not keep an install waiting.
//! They run one at a time, in rounds, and hold the shelf only while a folder is replaced. What
//! went wrong is in memory only.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::marketplaces;
use super::service::{Failure, Inner, Plugins, Refused, in_time};

/// Seconds a download of a marketplace is new enough for.
const FRESH: i64 = 24 * 60 * 60;

/// Seconds before something that failed is tried again.
const AGAIN: i64 = 60 * 60;

#[derive(Default)]
pub(super) struct State {
    /// What is checked now, and then what waits for it.
    round: Vec<Item>,
    /// Whether a task works on the round.
    running: bool,
    /// By the id of the marketplace.
    failed: BTreeMap<String, Failed>,
}

#[derive(Clone)]
struct Item {
    id: String,
    /// Its id.
    marketplace: String,
    /// Whether a refresh has downloaded it since.
    refreshed: bool,
}

struct Failed {
    /// Masked.
    message: String,
    /// Unix seconds.
    at: i64,
}

impl Failed {
    fn is_recent(&self, now: i64) -> bool {
        now - self.at < AGAIN
    }
}

impl State {
    /// Each marketplace that is being checked or could not be.
    pub fn view(&self) -> Vec<Value> {
        let mut ids: Vec<&String> = Vec::new();
        let checking = self.round.iter().map(|item| &item.marketplace);
        for id in checking.chain(self.failed.keys()) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let view = |id: &String| {
            json!({
                "marketplace": id,
                "checking": self.has(id),
                "error": self.failed.get(id).map(|failed| &failed.message),
            })
        };
        ids.into_iter().map(view).collect()
    }

    fn has(&self, marketplace: &str) -> bool {
        let mut items = self.round.iter();
        items.any(|item| item.marketplace == marketplace)
    }

    /// Forgets that the marketplace could not be checked, and when that was.
    pub fn forget_error(&mut self, marketplace: &str) {
        self.failed.remove(marketplace);
    }

    /// The marketplace was downloaded, by a refresh or a check.
    pub fn downloaded(&mut self, marketplace: &str, by_refresh: bool) {
        self.forget_error(marketplace);
        if by_refresh {
            let items = self.round.iter_mut();
            items
                .filter(|item| item.marketplace == marketplace)
                .for_each(|item| item.refreshed = true);
        }
    }

    /// The marketplace was removed.
    pub fn removed(&mut self, marketplace: &str) {
        self.forget_error(marketplace);
        self.round.retain(|item| item.marketplace != marketplace);
    }
}

impl Plugins {
    /// Starts to check what nobody has checked for a while, unless that goes on already. Does
    /// not wait for it.
    pub(crate) async fn check(&self) -> Result<(), Refused> {
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let started = tokio::task::spawn_blocking(move || {
            // Until they are in the round: one removed before that would stay there.
            let _shelf = shelf;
            let due = due(&inner).map_err(Refused::Internal)?;
            start(&inner, due)
        });
        started
            .await
            .map_err(|e| Refused::Internal(e.to_string()))?
    }
}

/// The ids of the marketplaces to check now. Blocks.
fn due(inner: &Inner) -> Result<Vec<String>, String> {
    let rows = inner.settings.db.call_blocking(|c| marketplaces::rows(c))?;
    let now = inner.settings.clock.now();
    let held = inner.lock();
    let has_failed = |id: &String| {
        let failed = held.checks.failed.get(id);
        failed.is_some_and(|failed| failed.is_recent(now))
    };
    Ok(rows
        .into_iter()
        .filter(|row| now - row.refreshed_at > FRESH && !has_failed(&row.id))
        .map(|row| row.id)
        .collect())
}

/// Puts these marketplaces in the round, but for those that are in it, and has it run.
fn start(inner: &Arc<Inner>, due: Vec<String>) -> Result<(), Refused> {
    {
        let mut held = inner.lock();
        if held.stopping {
            return Err(Refused::Stopping);
        }
        for marketplace in due {
            if !held.checks.has(&marketplace) {
                held.checks.round.push(Item {
                    id: ulid::Ulid::new().to_string(),
                    marketplace,
                    refreshed: false,
                });
            }
        }
        if held.checks.running || held.checks.round.is_empty() {
            return Ok(());
        }
        held.checks.running = true;
        while held.tasks.try_join_next().is_some() {}
        held.tasks.spawn(run_round(inner.clone()));
    }
    inner.publish(false);
    Ok(())
}

/// The round that runs. Dropping it ends the round, also after a panic.
struct Round {
    inner: Arc<Inner>,
    is_over: bool,
}

impl Round {
    /// What to check next; `None` ends the round.
    fn next(&mut self) -> Option<Item> {
        let mut held = self.inner.lock();
        let next = held.checks.round.first().cloned();
        if next.is_none() {
            held.checks.running = false;
            self.is_over = true;
        }
        next
    }
}

impl Drop for Round {
    fn drop(&mut self) {
        {
            let mut held = self.inner.lock();
            if held.stopping {
                return;
            }
            if !self.is_over {
                held.checks.running = false;
                held.checks.round.clear();
            }
        }
        self.inner.publish(true);
    }
}

async fn run_round(inner: Arc<Inner>) {
    let mut round = Round {
        inner: inner.clone(),
        is_over: false,
    };
    while let Some(item) = round.next() {
        if !item.refreshed {
            check(&inner, &item).await;
        }
        inner
            .lock()
            .checks
            .round
            .retain(|there| there.id != item.id);
    }
}

async fn check(inner: &Arc<Inner>, item: &Item) {
    let work = inner.work().join(&item.id);
    let changed = Arc::default();
    let again = download_again(inner, item, work.clone(), &changed);
    let done = in_time(inner, &work, &changed, again).await;
    let what = format!("plugin check of marketplace {}", item.marketplace);
    let log = &inner.settings.log;
    let Err(why) = done else {
        log.info(&format!("{what} done"));
        return;
    };
    // Not the message: git's can name the address.
    log.info(&format!("{what} failed: {}", why.code));
    let failed = Failed {
        message: why.message,
        at: inner.settings.clock.now(),
    };
    let mut held = inner.lock();
    // Not when it was removed, or a refresh has worked, meanwhile.
    let mut items = held.checks.round.iter();
    if items.any(|there| there.id == item.id && !there.refreshed) {
        held.checks.failed.insert(item.marketplace.clone(), failed);
    }
}

/// Downloads the marketplace, and puts it in place unless a refresh was faster or it was removed.
async fn download_again(
    inner: &Arc<Inner>,
    item: &Item,
    work: PathBuf,
    changed: &Arc<AtomicBool>,
) -> Result<(), Failure> {
    let id = item.marketplace.clone();
    let db = &inner.settings.db;
    let row = db
        .call(move |c| marketplaces::address_and_commit(c, &id))
        .await;
    let Some((url, at)) = row.map_err(|e| inner.internal(e))? else {
        return Ok(());
    };
    let new = marketplaces::fetch(inner, &url, &work).await?;
    marketplaces::replace(inner, &item.marketplace, new, Some(at), changed).await
}
