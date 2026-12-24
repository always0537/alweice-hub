//! For the tests of the plugins (PRD-53): marketplaces as Git repositories on this machine, and
//! a git that waits; and agents whose plugins are in memory only ([`FakePlugins`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use hub_agent::plugins::{Found, Hub, Marker, PluginDriver, PluginError};
use hub_agent::quota::BoxFuture;
use hub_agent::session::AgentCtx;
use hub_core::plugins::inspect::inspect;
use hub_core::plugins::market::{Entry, Source};
use hub_core::plugins::package;
use hub_core::server::PluginDrivers;
use serde_json::Value;
use tokio::sync::Semaphore;

use super::TestCore;

/// The machine's git (CI has one).
pub fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

/// Runs git in `dir`; its first line of output. Fails the test when git fails.
pub fn sh(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(git());
    cmd.arg("-C").arg(dir);
    cmd.args([
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
    ]);
    cmd.args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]);
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        cmd.env_remove(var);
    }
    let out = cmd.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().unwrap_or("").trim().to_string()
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A repository that can be downloaded.
pub struct Repo {
    pub dir: PathBuf,
}

impl Repo {
    /// A new one called `name` beside the core's folders, with `files` in its only commit.
    pub fn new(c: &TestCore, name: &str, files: &[(&str, &str)]) -> Repo {
        let dir = c.dir.path().join("repos").join(name);
        fs::create_dir_all(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        let repo = Repo { dir };
        repo.commit(files);
        repo
    }

    /// One with this `marketplace.json`, and `files`.
    pub fn market(c: &TestCore, name: &str, json: &Value, files: &[(&str, &str)]) -> Repo {
        let repo = Repo::new(c, name, files);
        repo.offer(json);
        repo
    }

    /// Commits another `marketplace.json`; the commit's id.
    pub fn offer(&self, json: &Value) -> String {
        self.commit(&[(".claude-plugin/marketplace.json", &json.to_string())])
    }

    /// Writes `files` and commits all there is; the commit's id.
    pub fn commit(&self, files: &[(&str, &str)]) -> String {
        for (rel, text) in files {
            write(&self.dir, rel, text);
        }
        sh(&self.dir, &["add", "--all"]);
        let commit = ["commit", "-q", "--no-verify", "--allow-empty", "-m", "x"];
        sh(&self.dir, &commit);
        sh(&self.dir, &["rev-parse", "HEAD"])
    }

    pub fn url(&self) -> String {
        file_url(&self.dir)
    }
}

pub fn file_url(path: &Path) -> String {
    let path = path.to_str().unwrap().replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

/// A git that waits for the file `gate`, and then is the machine's.
pub fn waiting_git(c: &TestCore, gate: &Path) -> PathBuf {
    let dir = c.dir.path().join("waiting-git");
    fs::create_dir_all(&dir).unwrap();
    let (gate, git) = (gate.display(), git());
    let git = git.display();
    #[cfg(windows)]
    let (name, script) = (
        "git.cmd",
        format!(
            "@echo off\r\n:wait\r\nif exist \"{gate}\" goto run\r\n\
             ping -n 2 127.0.0.1 >nul\r\ngoto wait\r\n\
             :run\r\n\"{git}\" %*\r\nexit /b %errorlevel%\r\n"
        ),
    );
    #[cfg(unix)]
    let (name, script) = (
        "git",
        format!("#!/bin/sh\nwhile [ ! -e '{gate}' ]; do sleep 0.1; done\nexec '{git}' \"$@\"\n"),
    );
    let path = dir.join(name);
    fs::write(&path, script).unwrap();
    hub_platform::make_executable(&path).unwrap();
    path
}

pub fn store(c: &TestCore) -> PathBuf {
    c.data_dir().join("plugins").join("store")
}

/// Puts the plugin `name` of the marketplace with the id `marketplace` in the core's store, as
/// installing it does, with `files`.
pub fn install(c: &TestCore, marketplace: &str, name: &str, files: &[(&str, &str)]) {
    let dir = c.dir.path().join("packed").join(name);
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
    };
    package::package(&dir, &entry, &found, &store(c), "alweice-hub-test", &marker).unwrap();
}

/// The plugins of every kind of agent, in memory, in place of the agents' own drivers
/// (`TestHooks::plugin_drivers`). Agents of one kind share theirs. Clones are the same one.
#[derive(Clone, Default)]
pub struct FakePlugins(Arc<Mutex<Fakes>>);

#[derive(Default)]
struct Fakes {
    /// By kind.
    plugins: HashMap<String, Vec<Found>>,
    calls: Vec<String>,
    /// By call, as `calls` has it but for the name of a plugin: `claude list`.
    failing: HashMap<String, String>,
    held: HashMap<String, Arc<Semaphore>>,
    /// The kind, and the MCP server it does not load.
    unusable: HashSet<(String, String)>,
}

impl FakePlugins {
    pub fn drivers(&self) -> PluginDrivers {
        let fakes = self.clone();
        PluginDrivers(Arc::new(move |kind: &str| {
            Arc::new(FakeDriver {
                kind: kind.to_string(),
                fakes: fakes.clone(),
            })
        }))
    }

    fn with<T>(&self, f: impl FnOnce(&mut Fakes) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }

    /// Installs a plugin in `kind`, as if it had been there before.
    pub fn put(&self, kind: &str, plugin: Found) {
        self.with(|f| f.plugins.entry(kind.into()).or_default().push(plugin));
    }

    /// The plugins `kind` has now.
    pub fn plugins(&self, kind: &str) -> Vec<Found> {
        self.with(|f| f.plugins.get(kind).cloned().unwrap_or_default())
    }

    /// Every call so far, in order: `claude list`, `codex turn_on jira`.
    pub fn calls(&self) -> Vec<String> {
        self.with(|f| f.calls.clone())
    }

    /// From now on `method` of `kind` fails with `message`.
    pub fn fail(&self, kind: &str, method: &str, message: &str) {
        self.with(|f| f.failing.insert(format!("{kind} {method}"), message.into()));
    }

    /// From now on every call of `method` of `kind` waits for a permit of the semaphore.
    pub fn hold(&self, kind: &str, method: &str) -> Arc<Semaphore> {
        let permits = Arc::new(Semaphore::new(0));
        self.with(|f| f.held.insert(format!("{kind} {method}"), permits.clone()));
        permits
    }

    /// `kind` does not load the MCP server `server`.
    pub fn cannot_use(&self, kind: &str, server: &str) {
        self.with(|f| f.unusable.insert((kind.into(), server.into())));
    }
}

struct FakeDriver {
    kind: String,
    fakes: FakePlugins,
}

impl FakeDriver {
    /// Notes the call, waits when it is held, and fails when it is to.
    async fn call(&self, method: &str, name: &str) -> Result<(), PluginError> {
        let call = format!("{} {method}", self.kind);
        let held = self.fakes.with(|f| {
            f.calls
                .push(format!("{call} {name}").trim_end().to_string());
            f.held.get(&call).cloned()
        });
        if let Some(held) = held {
            held.acquire().await.unwrap().forget();
        }
        match self.fakes.with(|f| f.failing.get(&call).cloned()) {
            Some(message) => Err(PluginError::new(&message)),
            None => Ok(()),
        }
    }

    fn change<T>(&self, f: impl FnOnce(&mut Vec<Found>) -> T) -> T {
        let kind = self.kind.clone();
        self.fakes
            .with(|fakes| f(fakes.plugins.entry(kind).or_default()))
    }
}

impl PluginDriver for FakeDriver {
    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool {
        self.fakes.with(|f| {
            let unusable = |server: &String| (self.kind.clone(), server.clone());
            !mcp.keys()
                .any(|server| f.unusable.contains(&unusable(server)))
        })
    }

    fn list<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
    ) -> BoxFuture<'a, Result<Vec<Found>, PluginError>> {
        Box::pin(async {
            self.call("list", "").await?;
            Ok(self.change(|plugins| plugins.clone()))
        })
    }

    fn turn_on<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        reinstall: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.call("turn_on", name).await?;
            let in_store = package::installed(hub.store)
                .into_iter()
                .find(|plugin| plugin.marker.plugin == name);
            let in_store = in_store.ok_or_else(|| PluginError::new("not in the store"))?;
            self.change(|plugins| {
                if plugins.iter().any(|p| p.name == name && !p.ours) {
                    return Err(PluginError::new("installed from another marketplace"));
                }
                match plugins.iter_mut().find(|p| p.name == name) {
                    Some(plugin) => {
                        plugin.enabled = true;
                        if reinstall {
                            plugin.version = in_store.version;
                        }
                    }
                    None => plugins.push(Found {
                        marketplace: Some(hub.market.to_string()),
                        version: in_store.version,
                        ..found(name, true, true)
                    }),
                }
                Ok(())
            })
        })
    }

    fn turn_off<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.call("turn_off", name).await?;
            self.change(|plugins| {
                let own = plugins.iter_mut().filter(|p| p.name == name && p.ours);
                own.for_each(|plugin| plugin.enabled = false);
            });
            Ok(())
        })
    }

    fn remove<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.call("remove", name).await?;
            self.change(|plugins| plugins.retain(|p| p.name != name || !p.ours));
            Ok(())
        })
    }
}

/// A plugin in an agent, version `1.0.0`; one that is not `ours` is from the marketplace
/// `elsewhere`.
pub fn found(name: &str, ours: bool, enabled: bool) -> Found {
    let marketplace = if ours {
        "alweice-hub-test"
    } else {
        "elsewhere"
    };
    Found {
        name: name.to_string(),
        marketplace: Some(marketplace.to_string()),
        version: Some("1.0.0".to_string()),
        enabled,
        ours,
        error: None,
    }
}
