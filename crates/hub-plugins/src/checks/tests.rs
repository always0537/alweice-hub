use std::collections::BTreeSet;
use std::fs;
use std::time::Duration;

use hub_agent_base::Kinds;
use hub_agent_base::plugins::MARKER_FILE;
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;

use super::*;
use crate::service::{KEEP, LIMIT, SETTLE_LIMIT, SYNC, Settings};
use crate::testing::{file_url, sh, write};
use crate::{Hooks, address, store};

const START: i64 = 1_800_000_000;

#[test]
fn when_it_is_due() {
    let now = 1_800_000_000;
    let hour = 60 * 60;
    for (refreshed, failed, expected) in [
        (now - hour + 1, None, false),
        (now - hour, None, true),
        // How long ago it last worked does not matter then.
        (now - 5 * hour, Some(now - hour + 1), false),
        (now - 5 * hour, Some(now - hour), true),
        (now + 1, None, true),
        (now - 5 * hour, Some(now + 1), true),
        (now, None, false),
    ] {
        let due = is_due(refreshed, failed, now);
        assert_eq!(due, expected, "{refreshed} {failed:?}");
    }
}

/// The plugins part alone, without agents, and marketplaces on this machine.
struct Alone {
    dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    plugins: Plugins,
}

impl Alone {
    async fn start(auto: bool) -> Alone {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(START));
        let plugins = Plugins::start(Settings {
            data_dir: dir.path().join("data"),
            agent_env: None,
            kinds: Kinds::new(&[]),
            drivers: None,
            db: {
                fs::create_dir(dir.path().join("data")).unwrap();
                Db::new(store::open(&dir.path().join("data")).unwrap())
            },
            clock: clock.clone(),
            log: Log::new(dir.path()),
            git: Hooks::default().git(),
            limit: LIMIT,
            settle_limit: SETTLE_LIMIT,
            sync: SYNC,
            keep: KEEP,
            auto,
            publish: Arc::new(|_, _| {}),
            notices: tokio::sync::mpsc::unbounded_channel().0,
        });
        Alone {
            plugins: plugins.await.unwrap(),
            dir,
            clock,
        }
    }

    fn inner(&self) -> &Arc<Inner> {
        &self.plugins.0
    }

    fn repo(&self, name: &str) -> PathBuf {
        self.dir.path().join("repos").join(name)
    }

    /// Adds the marketplace `name`; its id. With `far` it offers that plugin, which is installed and
    /// whose repository is not there.
    async fn add(&self, name: &str, far: Option<&str>) -> String {
        let repo = self.repo(name);
        let gone = file_url(&self.repo("gone"));
        let plugin = |far| json!({ "name": far, "source": { "source": "url", "url": gone } });
        let plugins: Vec<Value> = far.into_iter().map(plugin).collect();
        let offered = json!({ "name": name, "plugins": plugins });
        write(
            &repo,
            ".claude-plugin/marketplace.json",
            &offered.to_string(),
        );
        sh(&repo, &["init", "-q", "-b", "main"]);
        sh(&repo, &["add", "--all"]);
        sh(&repo, &["commit", "-q", "--no-verify", "-m", "x"]);
        let Ok(address) = address::parse(&file_url(&repo)) else {
            panic!("not an address")
        };
        self.plugins.add(address).await.unwrap();
        self.settled().await;
        let db = &self.inner().settings.db;
        let row = db.call(|c| marketplaces::rows(c)).await.unwrap().pop();
        let id = row.unwrap().id;
        if let Some(far) = far {
            let folder = self.inner().store().join("plugins").join(far);
            write(&folder, "skills/a/SKILL.md", "x");
            let marker = json!({
                "plugin": far, "marketplace": id, "marketplaceName": name, "commit": "c",
                "packedAt": "2026-12-26T00:00:00Z", "hub": "01H",
            });
            write(&folder, MARKER_FILE, &marker.to_string());
        }
        id
    }

    fn take_away(&self, name: &str) {
        let repo = self.repo(name);
        fs::rename(&repo, repo.with_extension("away")).unwrap();
    }

    /// Waits until no job, no round and no look goes on. Until then nobody is told of a round that
    /// runs.
    async fn settled(&self) {
        let ended = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                {
                    let held = self.inner().lock();
                    let is_running = held.checks.running;
                    assert!(!is_running || held.auto.last.is_none());
                    let is_over = held.auto.is_idle() && held.unfinished_tasks().is_empty();
                    if !is_running && is_over {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        ended.await.expect("it goes on");
    }

    /// What was told since the last time; `None` when nothing was.
    fn told(&self) -> Option<Found> {
        let told = self.inner().lock().auto.last.take();
        told.map(|(found, _)| found)
    }

    async fn refresh(&self, id: &str) {
        self.plugins.refresh(id.to_string()).await.unwrap();
        self.settled().await;
    }
}

/// The marketplace, the plugin, and the code, of each.
fn failures(found: &Found) -> Vec<(&str, Option<&str>, &str)> {
    let failed = found.failed.iter();
    failed
        .map(|not| (&*not.marketplace, not.plugin.as_deref(), not.why.code))
        .collect()
}

fn ids(ids: &[&String]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

const FAILED: &str = "DOWNLOAD_FAILED";

#[tokio::test]
async fn what_a_round_tells() {
    let alone = Alone::start(true).await;
    let good = alone.add("good", None).await;
    let bad = alone.add("bad", None).await;
    let holder = alone.add("holder", Some("far")).await;
    let off_bad = alone.add("off-bad", None).await;
    let off_holder = alone.add("off-holder", Some("other")).await;
    alone.take_away("bad");
    alone.take_away("off-bad");
    for id in [&off_bad, &off_holder] {
        let set = alone.plugins.set_marketplace_auto(id.clone(), false);
        set.await.unwrap();
    }
    assert_eq!(alone.told(), None);

    // As a page has them checked.
    alone.clock.advance(FRESH + 1);
    alone.plugins.check().await.unwrap();
    alone.settled().await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&good, &holder, &off_holder]));
    let failed = [(&*bad, None, FAILED), (&*holder, Some("far"), FAILED)];
    assert_eq!(failures(&told), failed);
    assert_eq!(alone.told(), None);

    // Every hour.
    alone.clock.advance(EVERY);
    look_for_due(alone.inner()).await;
    alone.settled().await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&good, &holder]));
    assert_eq!(failures(&told), failed);

    // One removed meanwhile, and one refreshed.
    alone.clock.advance(EVERY);
    look_for_due(alone.inner()).await;
    {
        let mut held = alone.inner().lock();
        held.checks.removed(&good);
        for item in &mut held.checks.round {
            item.is_late = item.marketplace == bad;
        }
    }
    alone.settled().await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&holder]));
    assert_eq!(failures(&told), failed[1..]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_a_refresh_tells() {
    let alone = Alone::start(true).await;
    let near = alone.add("near", None).await;
    let holder = alone.add("holder", Some("far")).await;
    alone.told();
    let failed = |marketplace: &str, plugin: Option<&str>| NotChecked {
        marketplace: marketplace.to_string(),
        plugin: plugin.map(str::to_string),
        why: Failure::new(FAILED, "x"),
    };

    // `settled` sees to it that this one is told of only after the round.
    alone.refresh(&holder).await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&holder]));
    assert_eq!(failures(&told), [(&*holder, Some("far"), FAILED)]);

    // While a round runs, which has found something before.
    {
        let mut held = alone.inner().lock();
        held.checks.running = true;
        held.checks.found.fail(failed(&near, None));
        held.checks.found.fail(failed(&holder, None));
    }
    alone.plugins.refresh(near.clone()).await.unwrap();
    let is_over = || alone.inner().lock().unfinished_tasks().is_empty();
    while !is_over() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(alone.told(), None);
    alone.inner().lock().checks.running = false;

    // Nothing to check after it: at once, with what is left from before.
    alone.refresh(&near).await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&near]));
    assert_eq!(failures(&told), [(&*holder, None, FAILED)]);

    alone.take_away("near");
    alone.refresh(&near).await;
    assert_eq!(alone.told(), None);

    // A plugin that is turned on is no round, but looked at too.
    for on in [false, true] {
        let set = alone.plugins.set_plugin_auto("far".to_string(), on);
        set.await.unwrap();
        alone.settled().await;
        assert_eq!(alone.told(), on.then(Found::default));
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_is_told_while_it_is_off() {
    let alone = Alone::start(false).await;
    let near = alone.add("near", None).await;
    let holder = alone.add("holder", Some("far")).await;
    alone.refresh(&near).await;
    alone.refresh(&holder).await;
    for on in [false, true] {
        let set = alone.plugins.set_plugin_auto("far".to_string(), on);
        set.await.unwrap();
    }
    assert_eq!(alone.told(), None);
    assert_eq!(alone.inner().lock().checks.found, Found::default());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn no_round_starts_while_the_core_stops() {
    let alone = Alone::start(true).await;
    alone.add("near", None).await;
    alone.clock.advance(EVERY);
    alone.plugins.shutdown().await;
    look_for_due(alone.inner()).await;
    let held = alone.inner().lock();
    assert!(!held.checks.running);
    assert!(held.checks.round.is_empty());
}

#[test]
fn what_was_found_later_counts() {
    let failed = |marketplace: &str, plugin: Option<&str>, why: &str| NotChecked {
        marketplace: marketplace.to_string(),
        plugin: plugin.map(str::to_string),
        why: Failure::new(FAILED, why),
    };
    let mut found = Found::default();
    found.succeed("a");
    found.fail(failed("a", Some("jira"), "one"));
    found.fail(failed("a", Some("JIRA"), "two"));
    found.fail(failed("a", Some("wiki"), "one"));
    let is_two = |not: &NotChecked| not.why.message == "two";
    assert_eq!(found.failed.iter().filter(|not| is_two(not)).count(), 1);
    assert_eq!(found.failed.len(), 2);
    assert_eq!(found.succeeded, ids(&[&"a".to_string()]));

    found.fail(failed("a", None, "one"));
    assert!(found.succeeded.is_empty());
    assert_eq!(found.failed.len(), 3);
    found.succeed("a");
    assert!(found.failed.is_empty());
}
