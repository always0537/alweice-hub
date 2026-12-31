use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent::adapters;
use hub_agent_base::plugins::Marker;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_platform::testing::write_fake_cli;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::address::{self, Address};
use crate::git::Git;
use crate::inspect::inspect;
use crate::market::{Entry, Source};
use crate::pending::{self, Pending};
use crate::service::{
    EVENT, Inner, KEEP, LIMIT, Plugins, Refused, SETTLE_LIMIT, SYNC, Settings, Task,
};
use crate::testing::{FakeGit, FakePlugins, SKILL, file_url, names_in, write};
use crate::{Hooks, package, store};

pub const MARKET: &str = "01M";

#[derive(Clone)]
pub struct Knobs {
    pub git: Option<Arc<dyn Git>>,
    pub limit: Duration,
    pub settle_limit: Duration,
    pub sync: Duration,
    pub keep: Duration,
    pub auto: bool,
}

pub struct Alone {
    dir: tempfile::TempDir,
    first: String,
    pub plugins: Plugins,
    pub fake: FakePlugins,
    pub git: FakeGit,
    pub clock: Arc<ManualClock>,
    pub knobs: Knobs,
    pub events: Arc<Mutex<Vec<Value>>>,
}

impl Alone {
    pub async fn start(kinds: &[&str]) -> Alone {
        let alone = Alone::start_with(kinds, |knobs| {
            knobs.git = Hooks::default().git();
            knobs.sync = SYNC;
            knobs.auto = true;
        });
        let alone = alone.await;
        for kind in &kinds[1..] {
            alone.fake.turn_on_copies(kind);
        }
        alone
    }

    pub async fn start_with(kinds: &[&str], configure: impl FnOnce(&mut Knobs)) -> Alone {
        let git = FakeGit::default();
        let mut knobs = Knobs {
            git: Some(Arc::new(git.clone())),
            limit: LIMIT,
            settle_limit: SETTLE_LIMIT,
            sync: Duration::from_secs(60 * 60),
            keep: KEEP,
            auto: false,
        };
        configure(&mut knobs);
        let dir = tempfile::tempdir().unwrap();
        let [data, home, bin] = ["data", "home", "bin"].map(|name| dir.path().join(name));
        for folder in [&data, &home, &bin] {
            fs::create_dir(folder).unwrap();
        }
        let fake = FakePlugins::default();
        let db = Db::new(store::open(&data).unwrap());
        let events = Arc::default();
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let alone = Alone {
            plugins: serve(dir.path(), db, &fake, &clock, &knobs, &events).await,
            dir,
            first: kinds.first().copied().unwrap_or_default().to_string(),
            fake,
            git,
            clock,
            knobs,
            events,
        };
        for kind in kinds {
            alone.add_agent(kind).await;
        }
        alone
    }

    pub async fn add_agent(&self, kind: &str) {
        self.install_cli(kind);
        let folder = adapters::find(kind).unwrap().default_dir(&self.home());
        fs::create_dir_all(folder).unwrap();
        self.add_agent_at(kind, kind, None).await;
    }

    pub async fn add_agent_at(&self, id: &str, kind: &str, folder: Option<&Path>) {
        let folder = folder.map(|folder| folder.to_str().unwrap().to_string());
        let (id, kind) = (id.to_string(), kind.to_string());
        self.db(move |c| {
            let sql = "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
                       VALUES (?1, ?2, ?3, ifnull(?3, ''), upper(?1), ?1)";
            c.execute(sql, params![id, kind, folder])
        })
        .await;
    }

    pub fn install_cli(&self, kind: &str) {
        write_fake_cli(&self.bin(), kind, "1.0.0").unwrap();
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    pub async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> T {
        self.inner().settings.db.call(f).await.unwrap()
    }

    pub async fn restart(&mut self) {
        self.plugins.shutdown().await;
        let db = self.inner().settings.db.clone();
        let (dir, clock, knobs) = (self.dir.path(), &self.clock, &self.knobs);
        self.plugins = serve(dir, db, &self.fake, clock, knobs, &self.events).await;
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.dir.path().join("logs/core.log")).unwrap_or_default()
    }

    pub fn inner(&self) -> &Arc<Inner> {
        &self.plugins.0
    }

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

    pub fn write(&self, rel: &str, text: &str) {
        write(&self.inner().marketplaces().join(MARKET), rel, text);
    }

    pub fn far(&self) -> PathBuf {
        self.dir.path().join("far")
    }

    pub async fn offer_far(&self, commit: &str, plugin: &str, found: Option<Value>) {
        let url = file_url(&self.far());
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
        write(&root, OFFERED, &offered);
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

    pub fn publish(&self, name: &str, offered: &Value) -> String {
        let files = [(OFFERED, &*offered.to_string())];
        self.git.commit(&url_of(name), &files)
    }

    pub async fn add(&self, name: &str, offered: &Value, files: &[(&str, &str)]) -> String {
        self.git.commit(&url_of(name), files);
        self.publish(name, offered);
        let added = self.plugins.add(address_of(&url_of(name)));
        assert_eq!(self.ended(added).await, None);
        let last = "SELECT id FROM plugin_marketplaces ORDER BY rowid DESC LIMIT 1";
        self.db(|c| c.query_row(last, [], |r| r.get(0))).await
    }

    pub async fn refresh(&self, marketplace: &str) -> Option<Value> {
        self.ended(self.plugins.refresh(marketplace.into())).await
    }

    pub async fn begin(&self, asked: impl Future<Output = Result<String, Refused>>) -> String {
        asked.await.unwrap()
    }

    pub async fn end_of(&self, job: &str) -> Option<Value> {
        let is_over = || self.job(job).is_none_or(|job| job["state"] == "failed");
        self.until("the job to end", is_over).await;
        self.job(job)
    }

    pub async fn ended(
        &self,
        asked: impl Future<Output = Result<String, Refused>>,
    ) -> Option<Value> {
        let job = self.begin(asked).await;
        self.end_of(&job).await
    }

    pub async fn add_jira(&self, name: &str) -> String {
        let files = [("jira/skills/a/SKILL.md", SKILL)];
        self.add(name, &offering(name, &["jira"]), &files).await
    }

    pub async fn take(&self, marketplace: &str, plugin: &str) -> Option<Value> {
        let asked = self.plugins.install(marketplace.into(), plugin.into());
        self.ended(asked).await
    }

    pub async fn switch(&self, plugin: &str, agent: &str, on: bool) -> Option<Value> {
        let asked = self.plugins.switch(plugin.into(), agent.into(), on);
        self.ended(asked).await
    }

    pub async fn uninstall(&self, plugin: &str) -> Option<Value> {
        self.ended(self.plugins.uninstall(plugin.into())).await
    }

    pub fn act_as_the_real_ones(&self) {
        self.fake.turn_on_copies("codex");
        self.fake.have_one_per_name("agy");
    }

    pub async fn held_at(&self, kind: &str, method: &str) {
        let has_waited = || self.fake.has_waited(kind, method);
        self.until("the agent to be asked", has_waited).await;
    }

    pub async fn downloading(&self, url: &str) {
        let has_waited = || self.git.has_waited(url);
        self.until("the download", has_waited).await;
    }

    pub fn progress(&self) -> Value {
        json!(self.plugins.progress())
    }

    pub fn jobs(&self) -> Vec<Value> {
        self.progress()["jobs"].as_array().unwrap().clone()
    }

    pub fn job(&self, id: &str) -> Option<Value> {
        self.jobs().into_iter().find(|job| job["id"] == id)
    }

    pub async fn list(&self) -> Value {
        json!(self.plugins.hub_list().await.unwrap())
    }

    pub async fn outside(&self, agent: &str) -> Value {
        json!(self.plugins.outside(agent, None).await.unwrap().unwrap())
    }

    pub async fn pending(&self) -> Vec<Pending> {
        self.db(|c| pending::all(c)).await
    }

    pub fn put_in_store(&self, marketplace: &str, name: &str, files: &[(&str, &str)]) {
        let dir = self.dir.path().join("packed").join(name);
        for (rel, text) in files {
            write(&dir, rel, text);
        }
        let entry = Entry {
            name: name.to_string(),
            description: None,
            version: None,
            source: Source::Path(String::new()),
            overrides: Default::default(),
        };
        let found = inspect(&dir, &entry).unwrap();
        let marker = Marker {
            plugin: name.to_string(),
            marketplace: marketplace.to_string(),
            marketplace_name: "qa".to_string(),
            commit: "2de00883bd2be8b8578b46ab09baf2c8731376de".to_string(),
            packed_at: "2026-12-25T00:00:00Z".to_string(),
            hub: "01JHUB".to_string(),
            content: None,
        };
        let (store, market) = (self.inner().store(), &self.inner().market);
        package::package(&dir, &entry, &found, &store, market, &marker).unwrap();
    }

    pub fn marker(&self, plugin: &str) -> Marker {
        Marker::read(&self.inner().store().join("plugins").join(plugin)).unwrap()
    }

    pub fn stored(&self) -> Vec<String> {
        names_in(&self.inner().store().join("plugins"))
    }

    pub fn work(&self) -> Vec<String> {
        names_in(&self.inner().work())
    }

    pub fn changes(&self) -> Vec<String> {
        let mut calls = self.fake.calls();
        calls.retain(|call| !call.ends_with(" list"));
        calls
    }

    pub fn take_events(&self) -> Vec<Value> {
        std::mem::take(&mut self.events.lock().unwrap())
    }

    pub async fn time_passes(&self, time: Duration) {
        tokio::time::pause();
        tokio::time::advance(time).await;
        tokio::time::resume();
    }

    pub async fn install(&self, plugin: &str) {
        let asked = self.plugins.install(MARKET.into(), plugin.into());
        asked.await.unwrap();
        self.settled().await;
    }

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

    pub async fn settled(&self) {
        let is_idle = || self.inner().lock().unfinished_tasks().is_empty();
        self.until("no job", is_idle).await;
    }

    pub async fn busy(&self, plugin: &str) -> Arc<tokio::sync::Semaphore> {
        let permits = self.fake.hold(&self.first, "turn_off");
        let task = Task::Switch {
            marketplace: MARKET.into(),
            plugin: plugin.into(),
            agent: self.first.clone(),
            on: false,
        };
        self.plugins.enqueue(task).unwrap();
        let has_begun = || self.fake.has_waited(&self.first, "turn_off");
        self.until("the switch", has_begun).await;
        permits
    }
}

pub fn update(plugin: &str, is_auto: bool) -> Task {
    Task::Update {
        marketplace: MARKET.into(),
        plugin: plugin.into(),
        is_far: false,
        is_auto,
    }
}

pub const OFFERED: &str = ".claude-plugin/marketplace.json";

pub fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

pub fn url_of(name: &str) -> String {
    format!("https://git.example/{name}")
}

pub fn address_of(url: &str) -> Address {
    address::parse(url).unwrap()
}

async fn serve(
    dir: &Path,
    db: Db,
    fake: &FakePlugins,
    clock: &Arc<ManualClock>,
    knobs: &Knobs,
    events: &Arc<Mutex<Vec<Value>>>,
) -> Plugins {
    let (events, knobs) = (events.clone(), knobs.clone());
    let plugins = Plugins::start(Settings {
        data_dir: dir.join("data"),
        agent_env: Some(AgentEnv {
            home: dir.join("home"),
            search_path: Some(dir.join("bin").into_os_string()),
        }),
        kinds: Kinds::new(adapters::ALL),
        drivers: Some(fake.drivers(Kinds::new(adapters::ALL))),
        db,
        clock: clock.clone(),
        log: Log::new(dir),
        git: knobs.git,
        limit: knobs.limit,
        settle_limit: knobs.settle_limit,
        sync: knobs.sync,
        keep: knobs.keep,
        auto: knobs.auto,
        publish: Arc::new(move |kind, data| {
            assert_eq!(kind, EVENT);
            events.lock().unwrap().push(data);
        }),
        notices: mpsc::unbounded_channel().0,
    });
    plugins.await.unwrap()
}

mod tests;
