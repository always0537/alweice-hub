//! The plugins part alone, for the unit tests: agents whose plugins are in memory, and one
//! marketplace that is only a folder and a row.

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent::adapters;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

use crate::Hooks;
use crate::service::{Inner, KEEP, LIMIT, Plugins, SETTLE_LIMIT, SYNC, Settings, Task};
use crate::store;
use crate::testing::{FakePlugins, SKILL, file_url, write};

/// The id of the marketplace.
pub const MARKET: &str = "01M";

pub struct Alone {
    dir: tempfile::TempDir,
    pub plugins: Plugins,
    pub fake: FakePlugins,
    /// The data of every event so far.
    pub events: Arc<Mutex<Vec<Value>>>,
}

impl Alone {
    /// With an agent of each of `kinds`, whose id is its kind. Codex keeps copies.
    pub async fn start(kinds: &[&str]) -> Alone {
        let dir = tempfile::tempdir().unwrap();
        let [data, home, bin] = ["data", "home", "bin"].map(|name| dir.path().join(name));
        for folder in [&data, &home, &bin] {
            fs::create_dir(folder).unwrap();
        }
        let events: Arc<Mutex<Vec<Value>>> = Arc::default();
        let sent = events.clone();
        let fake = FakePlugins::default();
        fake.turn_on_copies("codex");
        let db = Db::new(store::open(&data).unwrap());
        for kind in kinds {
            write_fake_cli(&bin, kind, "1.0.0").unwrap();
            let folder = adapters::find(kind).unwrap().default_dir(&home);
            fs::create_dir_all(folder).unwrap();
            let id = kind.to_string();
            let added = db.call(move |c| {
                let sql = "INSERT INTO agents (id, kind, dir_key, name, name_key)
                           VALUES (?1, ?1, '', upper(?1), ?1)";
                c.execute(sql, [id])
            });
            added.await.unwrap();
        }
        let plugins = Plugins::start(Settings {
            data_dir: data,
            agent_env: Some(AgentEnv {
                home,
                search_path: Some(bin.into_os_string()),
            }),
            kinds: Kinds::new(adapters::ALL),
            drivers: Some(fake.drivers(Kinds::new(adapters::ALL))),
            db,
            clock: Arc::new(ManualClock::new(1_800_000_000)),
            log: Log::new(dir.path()),
            git: Hooks::default().git(),
            limit: LIMIT,
            settle_limit: SETTLE_LIMIT,
            sync: SYNC,
            keep: KEEP,
            auto: true,
            publish: Arc::new(move |_, data| sent.lock().unwrap().push(data)),
        });
        Alone {
            plugins: plugins.await.unwrap(),
            dir,
            fake,
            events,
        }
    }

    pub fn inner(&self) -> &Arc<Inner> {
        &self.plugins.0
    }

    /// The marketplace is at the commit `commit` now and has these plugins, each with this text
    /// at the end of its skill. Files that were there stay.
    pub async fn offer(&self, commit: &str, plugins: &[(&str, &str)]) {
        for (name, text) in plugins {
            self.write(
                &format!("{name}/skills/a/SKILL.md"),
                &format!("{SKILL}{text}"),
            );
        }
        let entry =
            |(name, _): &(&str, &str)| json!({ "name": name, "source": format!("./{name}") });
        self.offer_entries(commit, plugins.iter().map(entry).collect())
            .await;
    }

    /// Writes a file of the marketplace.
    pub fn write(&self, rel: &str, text: &str) {
        write(&self.inner().marketplaces().join(MARKET), rel, text);
    }

    /// The marketplace is at the commit `commit` now and has only `plugin`, in a repository that
    /// is not there. `found` is what was found in it, `None` when nobody has looked yet.
    pub async fn offer_far(&self, commit: &str, plugin: &str, found: Option<Value>) {
        let url = file_url(&self.dir.path().join("gone"));
        let source = json!({ "source": "url", "url": url });
        let entry = json!({ "name": plugin, "source": source });
        self.offer_entries(commit, vec![entry]).await;
        let Some(found) = found else {
            return;
        };
        let (plugin, commit) = (plugin.to_string(), commit.to_string());
        let kept = self.inner().settings.db.call(move |c| {
            let sql = "INSERT OR REPLACE INTO plugin_checks
                           (marketplace_id, plugin, commit_id, result) VALUES (?1, ?2, ?3, ?4)";
            c.execute(sql, [MARKET, &plugin, &commit, &found.to_string()])
        });
        kept.await.unwrap();
    }

    async fn offer_entries(&self, commit: &str, entries: Vec<Value>) {
        let root = self.inner().marketplaces().join(MARKET);
        let offered = json!({ "name": "qa", "plugins": entries }).to_string();
        write(&root, ".claude-plugin/marketplace.json", &offered);
        let commit = commit.to_string();
        let kept = self.inner().settings.db.call(move |c| {
            let sql = "INSERT INTO plugin_marketplaces
                           (id, name, url, url_key, commit_id, refreshed_at, added_at)
                       VALUES (?1, 'qa', 'x', 'x', ?2, 1800000000, 1800000000)
                       ON CONFLICT (id) DO UPDATE SET commit_id = excluded.commit_id";
            c.execute(sql, [MARKET, &commit])
        });
        kept.await.unwrap();
    }

    pub async fn install(&self, plugin: &str) {
        let asked = self.plugins.install(MARKET.into(), plugin.into());
        asked.await.unwrap();
        self.settled().await;
    }

    /// The text at the end of the plugin's skill in the store; empty while it is replaced.
    pub fn in_store(&self, plugin: &str) -> String {
        let skill = format!("plugins/{plugin}/skills/a/SKILL.md");
        let text = fs::read_to_string(self.inner().store().join(skill)).unwrap_or_default();
        text.strip_prefix(SKILL).unwrap_or_default().to_string()
    }

    pub async fn until(&self, what: &str, is_so: impl Fn() -> bool) {
        let waited = tokio::time::timeout(Duration::from_secs(60), async {
            while !is_so() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        assert!(waited.await.is_ok(), "never: {what}");
    }

    /// Waits until no job is left to do.
    pub async fn settled(&self) {
        let is_idle = || self.inner().lock().unfinished_tasks().is_empty();
        self.until("no job", is_idle).await;
    }

    /// Has a job run, on the agent `claude` and the installed `plugin`, until the permits have one;
    /// those asked for after it wait.
    pub async fn busy(&self, plugin: &str) -> Arc<tokio::sync::Semaphore> {
        let permits = self.fake.hold("claude", "turn_off");
        let task = Task::Switch {
            marketplace: MARKET.into(),
            plugin: plugin.into(),
            agent: "claude".into(),
            on: false,
        };
        self.plugins.enqueue(task).unwrap();
        self.until("the switch", || self.fake.has_waited("claude", "turn_off"))
            .await;
        permits
    }
}

/// An update of the installed `plugin`.
pub fn update(plugin: &str, is_auto: bool) -> Task {
    Task::Update {
        marketplace: MARKET.into(),
        plugin: plugin.into(),
        is_far: false,
        is_auto,
    }
}
