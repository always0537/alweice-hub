//! Looking for newer versions in the background (PRD-55): when a page asks for it, every
//! marketplace nobody has downloaded for a day is downloaded again, and then the installed
//! plugins of it that are kept in other repositories. No agent is asked, and no plugin changes.
//!
//! The checks are no jobs ([`super::service`]): one that hangs must not keep an install waiting.
//! They run one at a time, in rounds, and hold the shelf only while a folder is replaced. What
//! went wrong is in memory only.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::installed::look_elsewhere;
use super::list::{Checked, in_store};
use super::market::{Entry, Rev, Source, read_marketplace};
use super::marketplaces::{self, Row};
use super::package::{self, Installed};
use super::service::{Failure, Held, Inner, Plugins, Refused, in_time};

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
    /// By the id of the marketplace and the plugin's name in lower case: the plugins kept
    /// elsewhere that could not be checked.
    failed_plugins: HashMap<(String, String), Failed>,
    /// The marketplaces a refresh has downloaded that have such plugins to check once its job
    /// has ended.
    refreshed: HashSet<String>,
    /// By the id of the marketplace and the plugin's name: what was found in plugins kept
    /// elsewhere before the marketplace was downloaded again.
    before: HashMap<String, HashMap<String, Checked>>,
}

#[derive(Clone)]
struct Item {
    id: String,
    /// Its id.
    marketplace: String,
    /// Whether it is downloaded itself, and not only its plugins kept elsewhere.
    whole: bool,
    /// Whether the plugins that failed not long ago are tried too.
    all: bool,
    is_started: bool,
    /// A refresh has downloaded the marketplace since this was started, and goes on from there.
    is_late: bool,
}

impl Item {
    fn new(marketplace: String, whole: bool, all: bool) -> Item {
        Item {
            id: ulid::Ulid::new().to_string(),
            marketplace,
            whole,
            all,
            is_started: false,
            is_late: false,
        }
    }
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

    /// Why the plugin, which is kept elsewhere, could not be checked.
    pub fn error_of(&self, marketplace: &str, plugin: &str) -> Option<String> {
        let failed = self.failed_plugins.get(&key(marketplace, plugin));
        failed.map(|failed| failed.message.clone())
    }

    /// Forgets that `plugin` could not be checked, and when that was; with `None` the marketplace
    /// and every plugin of it.
    pub fn forget_errors(&mut self, marketplace: &str, plugin: Option<&str>) {
        match plugin {
            Some(plugin) => {
                self.failed_plugins.remove(&key(marketplace, plugin));
            }
            None => {
                self.failed.remove(marketplace);
                self.failed_plugins.retain(|(of, _), _| of != marketplace);
            }
        }
    }

    /// The marketplace was removed.
    pub fn removed(&mut self, marketplace: &str) {
        self.forget_errors(marketplace, None);
        self.round.retain(|item| item.marketplace != marketplace);
        self.before.remove(marketplace);
    }

    /// Whether what `item` finds still counts: not when its marketplace was removed, or
    /// refreshed.
    fn is_wanted(&self, item: &Item) -> bool {
        let mut items = self.round.iter();
        items.any(|there| there.id == item.id && !there.is_late)
    }
}

fn key(marketplace: &str, plugin: &str) -> (String, String) {
    (marketplace.to_string(), plugin.to_lowercase())
}

/// The marketplace was downloaded again, by a refresh or a check; `before` is what was known of
/// its plugins until then. Blocks, with the shelf held.
pub(super) fn downloaded(
    inner: &Inner,
    marketplace: &str,
    before: HashMap<String, Checked>,
    by_refresh: bool,
) -> Result<(), String> {
    let has_rest = by_refresh && {
        let (rows, mut checks) = rows_and_checks(inner)?;
        let installed = package::installed(&inner.store());
        let mut rows = rows.into_iter().filter(|row| row.id == marketplace);
        rows.any(|row| {
            let checks = checks.remove(&row.id).unwrap_or_default();
            !unchecked(inner, &row, &checks, &installed).is_empty()
        })
    };
    let mut held = inner.lock();
    let state = &mut held.checks;
    state.failed.remove(marketplace);
    let known = state.before.entry(marketplace.to_string()).or_default();
    known.extend(before);
    if by_refresh {
        let items = state.round.iter_mut();
        for item in items.filter(|item| item.marketplace == marketplace) {
            if item.is_started {
                item.is_late = true;
            } else {
                (item.whole, item.all) = (false, true);
            }
        }
    }
    if has_rest {
        state.refreshed.insert(marketplace.to_string());
    }
    Ok(())
}

/// After a refresh: has the plugins kept elsewhere checked, if there are any. Whether a round
/// started.
pub(super) fn start_rest(inner: &Arc<Inner>, held: &mut Held, marketplace: &str) -> bool {
    if !held.checks.refreshed.remove(marketplace) {
        return false;
    }
    let mut items = held.checks.round.iter();
    if !items.any(|item| item.marketplace == marketplace && !item.is_started) {
        let item = Item::new(marketplace.to_string(), false, true);
        held.checks.round.push(item);
    }
    run(inner, held)
}

impl Plugins {
    /// Starts to check what nobody has checked for a while, unless that goes on already, and to
    /// look for agents that lack a plugin ([`super::fill`]). Does not wait for either.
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
            .map_err(|e| Refused::Internal(e.to_string()))??;
        self.fill();
        Ok(())
    }
}

type Checks = HashMap<String, HashMap<String, Checked>>;

/// Blocks.
fn rows_and_checks(inner: &Inner) -> Result<(Vec<Row>, Checks), String> {
    let db = &inner.settings.db;
    db.call_blocking(|c| Ok((marketplaces::rows(c)?, marketplaces::checks(c)?)))
}

/// What to check now. Blocks, with the shelf held.
fn due(inner: &Inner) -> Result<Vec<Item>, String> {
    let (rows, mut checks) = rows_and_checks(inner)?;
    let installed = package::installed(&inner.store());
    let now = inner.settings.clock.now();
    let mut due = Vec::new();
    for row in rows {
        let checks = checks.remove(&row.id).unwrap_or_default();
        let far = unchecked(inner, &row, &checks, &installed);
        let held = inner.lock();
        let failed = held.checks.failed.get(&row.id);
        let has_failed = failed.is_some_and(|failed| failed.is_recent(now));
        let whole = now - row.refreshed_at > FRESH && !has_failed;
        if whole
            || far
                .iter()
                .any(|far| !far.has_failed(&held.checks, &row, now))
        {
            due.push(Item::new(row.id, whole, false));
        }
    }
    Ok(due)
}

/// An installed plugin that is kept outside its marketplace.
struct Far {
    entry: Entry,
    /// The name it is installed under.
    name: String,
    /// The commit it was packed from.
    commit: String,
}

impl Far {
    fn has_failed(&self, state: &State, row: &Row, now: i64) -> bool {
        let failed = state.failed_plugins.get(&key(&row.id, &self.name));
        failed.is_some_and(|failed| failed.is_recent(now))
    }

    /// Whether it is at the commit its entry asks for, so that there is nothing new to download
    /// when `before` was found by the same entry.
    fn is_same_as(&self, before: &Checked) -> bool {
        let Source::Git { rev, .. } = &self.entry.source else {
            return false;
        };
        let is_there = matches!(rev, Some(Rev::Sha(sha)) if *sha == self.commit);
        is_there && before.is_whole() && before.is_of(&self.entry)
    }
}

/// The installed plugins of the marketplace `row` that are kept elsewhere and that nobody has
/// looked into since it was downloaded; `checks` is what is known. Blocks, with the shelf held.
fn unchecked(
    inner: &Inner,
    row: &Row,
    checks: &HashMap<String, Checked>,
    installed: &[Installed],
) -> Vec<Far> {
    let is_own = |plugin: &&Installed| plugin.marker.marketplace == row.id;
    if !installed.iter().any(|plugin| is_own(&plugin)) {
        return Vec::new();
    }
    // One that cannot be read offers nothing; the list says why.
    let offered = read_marketplace(&inner.marketplaces().join(&row.id));
    let entries = offered.map(|offered| offered.plugins).unwrap_or_default();
    let is_far = |entry: &Entry| matches!(entry.source, Source::Git { .. });
    entries
        .into_iter()
        .filter(|entry| is_far(entry) && !checks.get(&entry.name).is_some_and(Checked::is_whole))
        .filter_map(|entry| {
            let own = in_store(installed, &entry.name).filter(is_own)?;
            Some(Far {
                name: own.marker.plugin.clone(),
                commit: own.marker.commit.clone(),
                entry,
            })
        })
        .collect()
}

/// Puts these in the round, but for the marketplaces that are in it, and has it run.
fn start(inner: &Arc<Inner>, due: Vec<Item>) -> Result<(), Refused> {
    let starts = {
        let mut held = inner.lock();
        if held.stopping {
            return Err(Refused::Stopping);
        }
        for item in due {
            if !held.checks.has(&item.marketplace) {
                held.checks.round.push(item);
            }
        }
        run(inner, &mut held)
    };
    if starts {
        inner.publish(false);
    }
    Ok(())
}

/// Whether a round started: not when there is nothing in it, or it runs already.
fn run(inner: &Arc<Inner>, held: &mut Held) -> bool {
    if held.checks.running || held.checks.round.is_empty() {
        return false;
    }
    held.checks.running = true;
    while held.tasks.try_join_next().is_some() {}
    held.tasks.spawn(run_round(inner.clone()));
    true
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
        let next = held.checks.round.first_mut().map(|item| {
            item.is_started = true;
            item.clone()
        });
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
        check(&inner, &item).await;
        inner
            .lock()
            .checks
            .round
            .retain(|there| there.id != item.id);
    }
}

async fn check(inner: &Arc<Inner>, item: &Item) {
    let mut all = item.all;
    if item.whole {
        let work = inner.work().join(&item.id);
        let changed = Arc::default();
        let again = download_again(inner, item, work.clone(), &changed);
        match in_time(inner, &work, &changed, again).await {
            Ok(()) if !changed.load(Ordering::SeqCst) => return,
            Ok(()) => all = true,
            Err(why) => {
                let failed = failed(inner, "marketplace", item, why);
                let mut held = inner.lock();
                if held.checks.is_wanted(item) {
                    held.checks.failed.insert(item.marketplace.clone(), failed);
                }
            }
        }
    }
    let (row, rest) = match rest(inner, item, all).await {
        Ok(Some(rest)) => rest,
        Ok(None) => return,
        Err(e) => {
            inner.internal(e);
            return;
        }
    };
    for far in rest {
        if !inner.lock().checks.is_wanted(item) {
            return;
        }
        let work = inner.work().join(ulid::Ulid::new().to_string());
        let kept = Arc::default();
        let looked = async {
            let looked = look_elsewhere(inner, &row, &far.entry, &far.name, &work, &kept);
            looked.await.map(|_| ())
        };
        if let Err(why) = in_time(inner, &work, &kept, looked).await {
            let failed = failed(inner, "a plugin", item, why);
            let mut held = inner.lock();
            if held.checks.is_wanted(item) {
                let key = key(&row.id, &far.name);
                held.checks.failed_plugins.insert(key, failed);
            }
        }
    }
}

fn failed(inner: &Inner, what: &str, item: &Item, why: Failure) -> Failed {
    // Not the message: git's can name the address.
    inner.settings.log.info(&format!(
        "plugin check of {what} in {} failed: {}",
        item.marketplace, why.code
    ));
    Failed {
        message: why.message,
        at: inner.settings.clock.now(),
    }
}

/// The plugins of the marketplace that have to be downloaded. What is known of one that is at a
/// fixed commit is kept for the marketplace's new commit instead. `None` when the marketplace is
/// gone.
async fn rest(
    inner: &Arc<Inner>,
    item: &Item,
    all: bool,
) -> Result<Option<(Row, Vec<Far>)>, String> {
    let shelf = inner.read_shelf().await;
    let (reader, id) = (inner.clone(), item.marketplace.clone());
    let read = inner.blocking(move || {
        let _shelf = shelf;
        let inner = &*reader;
        let (rows, mut checks) = rows_and_checks(inner)?;
        let Some(row) = rows.into_iter().find(|row| row.id == id) else {
            return Ok(None);
        };
        let checks = checks.remove(&id).unwrap_or_default();
        let installed = package::installed(&inner.store());
        let now = inner.settings.clock.now();
        let mut rest = Vec::new();
        for far in unchecked(inner, &row, &checks, &installed) {
            let before = {
                let held = inner.lock();
                if !all && far.has_failed(&held.checks, &row, now) {
                    continue;
                }
                let known = held.checks.before.get(&id);
                known.and_then(|known| known.get(&far.entry.name)).cloned()
            };
            match before.filter(|before| far.is_same_as(before)) {
                Some(before) => {
                    let (db, name) = (&inner.settings.db, &far.entry.name);
                    db.call_blocking(|c| {
                        marketplaces::keep_check(c, &id, name, &row.commit, &before)
                    })?;
                    let mut held = inner.lock();
                    held.checks.forget_errors(&id, Some(&far.name));
                }
                None => rest.push(far),
            }
        }
        Ok(Some((row, rest)))
    });
    read.await.map_err(|why| why.message)?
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
