//! For the tests of the plugins (PRD-53): the helpers of `hub_plugins::testing`, marketplaces as
//! Git repositories on this machine, a git that waits, and cores whose agents have their plugins
//! in memory only.

use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};

use hub_agent::plugins::Marker;
use hub_platform::testing::write_fake_cli;
use hub_plugins::inspect::inspect;
use hub_plugins::market::{Entry, Source};
use hub_plugins::package;
use hub_plugins::service::PluginDrivers;
pub use hub_plugins::testing::*;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use super::live::PASSWORD;
use super::{Socket, TestCore, next, sign_in};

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

/// The machine's git, but it notes every run first, and can be made to wait.
pub struct NotedGit {
    dir: PathBuf,
    pub path: PathBuf,
}

impl NotedGit {
    pub fn new(c: &TestCore) -> NotedGit {
        let dir = c.dir.path().join("noted-git");
        fs::create_dir_all(&dir).unwrap();
        let at = |name: &str| dir.join(name).display().to_string();
        let (runs, hold, go, git) = (at("runs"), at("hold"), at("go"), git());
        let git = git.display();
        // Whether a run waits is settled before it is in `runs`: a test that sees it there may
        // take `hold` away at once.
        #[cfg(windows)]
        let (name, script) = (
            "git.cmd",
            format!(
                "@echo off\r\nset held=\r\n\
                 if not exist \"{hold}\" goto note\r\n\
                 set /p what=<\"{hold}\"\r\n\
                 echo %* | findstr /l /c:\"%what%\" >nul && set held=1\r\n\
                 :note\r\necho %* >> \"{runs}\"\r\n\
                 if not defined held goto run\r\n\
                 :wait\r\nif exist \"{go}\" goto run\r\n\
                 ping -n 2 127.0.0.1 >nul\r\ngoto wait\r\n\
                 :run\r\n\"{git}\" %*\r\nexit /b %errorlevel%\r\n"
            ),
        );
        #[cfg(unix)]
        let (name, script) = (
            "git",
            format!(
                "#!/bin/sh\nheld=\n\
                 if [ -e '{hold}' ] && echo \"$*\" | grep -qF -e \"$(cat '{hold}')\"; then\n\
                 held=1\nfi\necho \"$*\" >> '{runs}'\n\
                 while [ -n \"$held\" ] && [ ! -e '{go}' ]; do sleep 0.1; done\n\
                 exec '{git}' \"$@\"\n"
            ),
        );
        let path = dir.join(name);
        fs::write(&path, script).unwrap();
        hub_platform::make_executable(&path).unwrap();
        NotedGit { dir, path }
    }

    /// Every run so far, one line each.
    pub fn runs(&self) -> Vec<String> {
        let text = fs::read_to_string(self.dir.join("runs")).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    /// How many downloads of the repository `name` have started.
    pub fn downloads(&self, name: &str) -> usize {
        self.count(&[" clone ", " fetch "], name)
    }

    /// How often the repository `name` was asked for its newest commit.
    pub fn asks(&self, name: &str) -> usize {
        self.count(&[" ls-remote "], name)
    }

    /// The runs of one of `commands` for the repository `name`.
    fn count(&self, commands: &[&str], name: &str) -> usize {
        let is_one = |run: &&String| {
            commands.iter().any(|command| run.contains(command))
                && run.contains(&format!("/repos/{name}"))
        };
        self.runs().iter().filter(is_one).count()
    }

    /// Runs that start from now on wait for [`NotedGit::go`].
    pub fn hold(&self) {
        // In the arguments of every run.
        self.hold_only("-");
    }

    /// As [`NotedGit::hold`], for the runs with `text` in their arguments.
    pub fn hold_only(&self, text: &str) {
        let _ = fs::remove_file(self.dir.join("go"));
        fs::write(self.dir.join("hold"), format!("{text}\n")).unwrap();
    }

    /// Runs that start from now on do not wait; those that wait still do.
    pub fn let_new_ones_run(&self) {
        fs::remove_file(self.dir.join("hold")).unwrap();
    }

    pub fn go(&self) {
        fs::write(self.dir.join("go"), "").unwrap();
    }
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
        content: None,
    };
    package::package(&dir, &entry, &found, &store(c), "alweice-hub-test", &marker).unwrap();
}

/// `hub_plugins::testing::FakePlugins`, which falls back on the drivers of the real kinds.
#[derive(Clone, Default)]
pub struct FakePlugins(hub_plugins::testing::FakePlugins);

impl FakePlugins {
    pub fn drivers(&self) -> PluginDrivers {
        self.0
            .drivers(hub_agent::Kinds::new(hub_agent::adapters::ALL))
    }
}

impl Deref for FakePlugins {
    type Target = hub_plugins::testing::FakePlugins;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// A core with a password, and the cookie of a browser signed in to it.
pub fn core() -> (TestCore, String) {
    core_with(|_| {})
}

pub fn core_with(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    signed_in(super::start(), configure)
}

fn signed_in(mut c: TestCore, configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    c.set_password(PASSWORD);
    configure(&mut c);
    c.restart();
    let cookie = sign_in(&c);
    (c, cookie)
}

/// A core whose git waits until [`open`] is called.
pub fn core_with_waiting_git(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    core_with(|c| {
        c.hooks_mut().git = Some(waiting_git(c, &gate(c)));
        configure(c);
    })
}

pub fn gate(c: &TestCore) -> PathBuf {
    c.dir.path().join("gate")
}

pub fn open(c: &TestCore) {
    fs::write(gate(c), "").unwrap();
}

/// Adds the marketplace at `url`; its id.
pub fn add(c: &TestCore, cookie: &str, url: &str) -> String {
    let id = started(&post_marketplace(c, cookie, url));
    assert_eq!(ended(c, cookie, &id), None);
    let marketplaces = marketplaces(c);
    marketplaces.last().unwrap()["id"].as_str().unwrap().into()
}

/// The rows of the marketplaces, in the order they were added.
pub fn marketplaces(c: &TestCore) -> Vec<Value> {
    let db = c.db();
    let mut rows = db
        .prepare(
            "SELECT id, name, url, commit_id, refreshed_at FROM plugin_marketplaces ORDER BY rowid",
        )
        .unwrap();
    let read = |r: &rusqlite::Row| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "name": r.get::<_, String>(1)?,
            "url": r.get::<_, String>(2)?,
            "commit": r.get::<_, String>(3)?,
            "refreshed": r.get::<_, i64>(4)?,
        }))
    };
    rows.query_map([], read)
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

pub fn plugins_dir(c: &TestCore, name: &str) -> PathBuf {
    c.data_dir().join("plugins").join(name)
}

/// Every event sent so far and not read yet.
pub fn sent(c: &TestCore, socket: &mut Socket) -> Vec<Value> {
    c.state().publish("test.marker", json!({}));
    let mut events = Vec::new();
    loop {
        let event = next(socket);
        if event["type"] == "test.marker" {
            return events;
        }
        events.push(event);
    }
}

/// The folder an agent of `kind` uses when none was chosen.
pub fn default_dir(c: &TestCore, kind: &str) -> PathBuf {
    let kind = hub_agent::adapters::find(kind).unwrap();
    kind.default_dir(&c.home())
}

/// A core whose agents have their plugins in memory, with a CLI for each of `kinds` and an agent
/// of each in its default folder, called `A`, `B`, …; their ids.
pub fn core_with_agents(kinds: &[&str]) -> (TestCore, String, FakePlugins, Vec<String>) {
    core_with_agents_and(kinds, |_| {})
}

/// [`core_with_agents`], changed by `configure` before it is served.
pub fn core_with_agents_and(
    kinds: &[&str],
    configure: impl FnOnce(&mut TestCore),
) -> (TestCore, String, FakePlugins, Vec<String>) {
    with_agents(super::start(), kinds, configure)
}

/// [`core_with_agents_and`], and what the core has to tell of the plugins.
pub fn core_with_agents_and_notices(
    kinds: &[&str],
    configure: impl FnOnce(&mut TestCore),
) -> (
    (TestCore, String, FakePlugins, Vec<String>),
    UnboundedReceiver<Value>,
) {
    let (c, told) = super::start_with_notices();
    (with_agents(c, kinds, configure), told)
}

fn with_agents(
    c: TestCore,
    kinds: &[&str],
    configure: impl FnOnce(&mut TestCore),
) -> (TestCore, String, FakePlugins, Vec<String>) {
    let fake = FakePlugins::default();
    let (c, cookie) = signed_in(c, |c| {
        c.hooks_mut().drivers = Some(fake.drivers());
        configure(c);
    });
    let add = |(kind, name): (&&str, char)| {
        write_fake_cli(&c.bin(), kind, "1.0.0").unwrap();
        let id = agent(&c, kind, &name.to_string(), None);
        fs::create_dir_all(default_dir(&c, kind)).unwrap();
        id
    };
    let ids = kinds.iter().zip('A'..).map(add).collect();
    (c, cookie, fake, ids)
}

/// Adds the marketplace `more`, which offers everything in [`CANNOT`].
pub fn offer_what_cannot(c: &TestCore, cookie: &str) {
    let plugins = CANNOT.map(|(name, ..)| match name {
        "needs-settings" => json!({ "name": name, "source": format!("./{name}"),
                                    "userConfig": { "token": {} } }),
        "needs-others" => json!({ "name": name, "source": format!("./{name}"),
                                  "dependencies": ["other"] }),
        "npm" => json!({ "name": name, "source": { "source": "npm", "package": "x" } }),
        _ => json!({ "name": name, "source": format!("./{name}") }),
    });
    let files = CANNOT.iter().flat_map(|(name, files, _)| {
        files
            .iter()
            .map(move |(path, text)| (format!("{name}/{path}"), *text))
    });
    let files: Vec<(String, &str)> = files.collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let offered = json!({ "name": "more", "plugins": plugins });
    add(c, cookie, &Repo::market(c, "more", &offered, &files).url());
    let skill = [("skills/a/SKILL.md", SKILL)];
    install(c, "01ANOTHER", "taken", &skill);
}
