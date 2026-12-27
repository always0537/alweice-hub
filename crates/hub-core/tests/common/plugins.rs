//! For the tests of the plugins (PRD-53): marketplaces as Git repositories on this machine, and
//! a git that waits; agents whose plugins are in memory only ([`FakePlugins`]); and what the
//! tests ask a core.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent::plugins::{
    Found, Hub, Marker, NotWritten, Plan, PluginDriver, PluginError, ProjectAt, ProjectCopy,
    ProjectProblem, Stamp, Written,
};
use hub_agent::quota::BoxFuture;
use hub_agent::session::AgentCtx;
use hub_core::plugins::inspect::inspect;
use hub_core::plugins::market::{Entry, Source};
use hub_core::plugins::package;
use hub_core::server::PluginDrivers;
use hub_platform::dir_key;
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::live::PASSWORD;
use super::machines::{browser, eventually, with_token};
use super::{Resp, Socket, TestCore, next, sign_in, try_connect};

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
        let is_one = |run: &&String| {
            (run.contains(" clone ") || run.contains(" fetch "))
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

/// The plugins of every kind of agent, in memory, in place of the agents' own drivers
/// (`TestHooks::plugin_drivers`). Agents of one kind share theirs. Clones are the same one.
#[derive(Clone, Default)]
pub struct FakePlugins(Arc<Mutex<Fakes>>);

#[derive(Default)]
struct Fakes {
    /// By kind.
    plugins: HashMap<String, Vec<Found>>,
    /// What only one project has, by kind and the key of the project's folder.
    in_projects: HashMap<(String, String), Vec<ProjectCopy>>,
    calls: Vec<String>,
    /// By call, as `calls` has it but for the name of a plugin: `claude list`; how often is
    /// `None` for always.
    failing: HashMap<String, (String, Option<usize>)>,
    held: HashMap<String, Arc<Semaphore>>,
    /// The calls that waited so far.
    waited: HashSet<String>,
    /// The kinds that keep a copy of their own.
    keeping: HashSet<String>,
    /// Those of them where installing a copy turns it on.
    turned_on: HashSet<String>,
    /// Those that have no plugin that is off.
    without_off: HashSet<String>,
    /// The kind, and the MCP server it does not load.
    unusable: HashSet<(String, String)>,
    with_folders: HashSet<String>,
    /// Those that go by the name of a plugin alone.
    by_name: HashSet<String>,
    /// The files of the plugins that go by name, by kind and plugin; [`some_files`] when there
    /// are none here.
    files: HashMap<(String, String), Files>,
    /// By kind: what a failed `install_copy` leaves of the user's own; `None` is nothing.
    broken: HashMap<String, Option<Files>>,
    /// The kind, the plugin and its marketplace.
    with_data: HashSet<(String, String, String)>,
    /// The `final_dir` of every `convert`.
    converted: Vec<PathBuf>,
    /// By kind; those that are not here have none.
    stamps: HashMap<String, Stamp>,
    /// By kind, what a project's own files turn off.
    excluded: HashMap<String, Vec<String>>,
}

/// Each file's place in a plugin, and its text.
pub type Files = BTreeMap<String, String>;

/// The files a plugin has that nobody gave any.
pub fn some_files() -> Files {
    let files = [("plugin.json", "{}"), ("skills/a/SKILL.md", "own")];
    files.map(|(rel, text)| (rel.into(), text.into())).into()
}

/// Every file in the folder `root`.
pub fn read_files(root: &Path) -> Files {
    let files = super::files_under(root).into_iter().map(|path| {
        let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        (rel.replace('\\', "/"), text)
    });
    files.collect()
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

    /// `kind` has no plugins, and nothing fails in it or waits.
    pub fn reset(&self, kind: &str) {
        self.with(|f| {
            f.plugins.remove(kind);
            f.files.retain(|(of, _), _| of != kind);
            f.broken.remove(kind);
            let is_other = |call: &String| !call.starts_with(&format!("{kind} "));
            f.failing.retain(|call, _| is_other(call));
            f.held.retain(|call, _| is_other(call));
        });
    }

    /// Installs a plugin in `kind`, as if it had been there before.
    pub fn put(&self, kind: &str, plugin: Found) {
        self.with(|f| f.plugins.entry(kind.into()).or_default().push(plugin));
    }

    /// Removes the plugin `name` from `kind`, as its user can.
    pub fn take(&self, kind: &str, name: &str) {
        self.with(|f| f.plugins.get_mut(kind).unwrap().retain(|p| p.name != name));
    }

    /// Removes every plugin `name` from `kind` but the Hub's.
    pub fn with_only_ours(&self, kind: &str, name: &str) {
        self.with(|f| {
            let plugins = f.plugins.get_mut(kind).unwrap();
            plugins.retain(|p| p.name != name || p.ours);
        });
    }

    /// Removes the Hub's plugin `name` from `kind`.
    pub fn with_only_own(&self, kind: &str, name: &str) {
        self.with(|f| {
            let plugins = f.plugins.get_mut(kind).unwrap();
            plugins.retain(|p| p.name != name || !p.ours);
        });
    }

    /// Installs a plugin in `kind` for the project at `root` only.
    pub fn put_in_project(&self, kind: &str, root: &Path, copy: ProjectCopy) {
        let place = (kind.to_string(), dir_key(root));
        self.with(|f| f.in_projects.entry(place).or_default().push(copy));
    }

    /// Removes what [`FakePlugins::put_in_project`] put there.
    pub fn clear_project(&self, kind: &str, root: &Path) {
        let place = (kind.to_string(), dir_key(root));
        self.with(|f| f.in_projects.remove(&place));
    }

    pub fn in_project(&self, kind: &str, root: &Path) -> Vec<ProjectCopy> {
        let place = (kind.to_string(), dir_key(root));
        self.with(|f| f.in_projects.get(&place).cloned().unwrap_or_default())
    }

    /// Whether the Hub's plugin `name` is on in `kind`; `None` when it is not there.
    pub fn ours(&self, kind: &str, name: &str) -> Option<bool> {
        let plugins = self.plugins(kind);
        let ours = plugins.iter().find(|p| p.name == name && p.ours);
        ours.map(|plugin| plugin.enabled)
    }

    pub fn plugins(&self, kind: &str) -> Vec<Found> {
        self.with(|f| f.plugins.get(kind).cloned().unwrap_or_default())
    }

    /// Every call so far, in order: `claude list`, `codex turn_on jira`; installing again
    /// what is there is `codex turn_on jira reinstall`.
    pub fn calls(&self) -> Vec<String> {
        self.with(|f| f.calls.clone())
    }

    /// From now on `method` of `kind` fails with `message`.
    pub fn fail(&self, kind: &str, method: &str, message: &str) {
        self.with(|f| {
            f.failing
                .insert(format!("{kind} {method}"), (message.into(), None))
        });
    }

    /// As [`FakePlugins::fail`], for the next `times` calls.
    pub fn fail_times(&self, kind: &str, method: &str, message: &str, times: usize) {
        self.with(|f| {
            f.failing
                .insert(format!("{kind} {method}"), (message.into(), Some(times)))
        });
    }

    /// From now on an `install_copy` of `kind` that fails leaves these files of the user's own
    /// plugin, or none and no plugin.
    pub fn break_own(&self, kind: &str, files: Option<Files>) {
        self.with(|f| f.broken.insert(kind.into(), files));
    }

    pub fn set_files(&self, kind: &str, name: &str, files: Files) {
        self.with(|f| f.files.insert((kind.into(), name.into()), files));
    }

    /// The files of the plugin `name` in `kind`, which goes by name.
    pub fn files(&self, kind: &str, name: &str) -> Files {
        let files = self.with(|f| f.files.get(&(kind.into(), name.into())).cloned());
        files.unwrap_or_else(some_files)
    }

    /// `method` of `kind` works again.
    pub fn mend(&self, kind: &str, method: &str) {
        self.with(|f| f.failing.remove(&format!("{kind} {method}")));
    }

    /// `kind` keeps a copy of its own, which only installing changes.
    pub fn keep_copies(&self, kind: &str) {
        self.with(|f| f.keeping.insert(kind.into()));
    }

    /// [`FakePlugins::keep_copies`], and installing one turns it on, as Codex does.
    pub fn turn_on_copies(&self, kind: &str) {
        self.keep_copies(kind);
        self.with(|f| f.turned_on.insert(kind.into()));
    }

    /// [`FakePlugins::keep_copies`], with folders, and what is off is not installed, as agy does.
    pub fn have_no_off(&self, kind: &str) {
        self.keep_copies(kind);
        self.use_folders(kind);
        self.with(|f| f.without_off.insert(kind.into()));
    }

    /// [`FakePlugins::have_no_off`], and there is one plugin of a name, as in agy.
    pub fn have_one_per_name(&self, kind: &str) {
        self.have_no_off(kind);
        self.with(|f| f.by_name.insert(kind.into()));
    }

    /// The plugin `name` from `marketplace` has saved data in `kind`.
    pub fn save_data(&self, kind: &str, name: &str, marketplace: &str) {
        let data = (kind.into(), name.into(), marketplace.into());
        self.with(|f| f.with_data.insert(data));
    }

    /// From now on every call of `method` of `kind` waits for a permit of the semaphore.
    /// Those that bring one agent to something wait and fail once they have worked too, as
    /// `install_copy done`.
    pub fn hold(&self, kind: &str, method: &str) -> Arc<Semaphore> {
        let permits = Arc::new(Semaphore::new(0));
        let call = format!("{kind} {method}");
        self.with(|f| {
            f.waited.remove(&call);
            f.held.insert(call, permits.clone())
        });
        permits
    }

    /// Whether a call came since [`FakePlugins::hold`].
    pub fn has_waited(&self, kind: &str, method: &str) -> bool {
        self.with(|f| f.waited.contains(&format!("{kind} {method}")))
    }

    /// `kind` does not load the MCP server `server`.
    pub fn cannot_use(&self, kind: &str, server: &str) {
        self.with(|f| f.unusable.insert((kind.into(), server.into())));
    }

    pub fn use_folders(&self, kind: &str) {
        self.with(|f| f.with_folders.insert(kind.into()));
    }

    /// Where each converted plugin was to be, in order.
    pub fn converted(&self) -> Vec<PathBuf> {
        self.with(|f| f.converted.clone())
    }

    /// The stamp of `kind` from now on.
    pub fn set_stamp(&self, kind: &str, stamp: Stamp) {
        self.with(|f| f.stamps.insert(kind.into(), stamp));
    }

    /// Every project's own files turn off `names` in `kind`.
    pub fn exclude(&self, kind: &str, names: &[&str]) {
        let names = names.iter().map(|name| name.to_string()).collect();
        self.with(|f| f.excluded.insert(kind.into(), names));
    }
}

struct FakeDriver {
    kind: String,
    fakes: FakePlugins,
}

impl FakeDriver {
    /// Notes the call, waits when it is held, and fails when it is to.
    async fn call(&self, method: &str, name: &str) -> Result<(), PluginError> {
        let call = format!("{} {method} {name}", self.kind);
        self.fakes
            .with(|f| f.calls.push(call.trim_end().to_string()));
        self.pass(method).await
    }

    /// Waits when `method` is held, and fails when it is to.
    async fn pass(&self, method: &str) -> Result<(), PluginError> {
        let call = format!("{} {method}", self.kind);
        let held = self.fakes.with(|f| f.held.get(&call).cloned());
        if let Some(held) = held {
            self.fakes.with(|f| f.waited.insert(call.clone()));
            held.acquire().await.unwrap().forget();
        }
        self.outcome(&call)
    }

    /// Fails when `call` is to, which counts as one time.
    fn outcome(&self, call: &str) -> Result<(), PluginError> {
        let failing = self.fakes.with(|f| match f.failing.get_mut(call)? {
            (_, Some(0)) => None,
            (message, times) => {
                *times = times.map(|times| times - 1);
                Some(message.clone())
            }
        });
        match failing {
            Some(message) => Err(PluginError::new(&message)),
            None => Ok(()),
        }
    }

    /// The kind's own: only for what works on the files of a project, and runs no CLI.
    fn real(&self) -> &'static dyn PluginDriver {
        hub_agent::adapters::find(&self.kind).unwrap().plugins()
    }

    fn is_in(&self, kinds: impl FnOnce(&Fakes) -> &HashSet<String>) -> bool {
        self.fakes.with(|f| kinds(f).contains(&self.kind))
    }

    /// Refuses when the only plugin called `name` there can be is someone else's.
    fn refuse_other(&self, name: &str) -> Result<(), PluginError> {
        let is_other = |p: &Found| p.name == name && !p.ours;
        if self.one_per_name() && self.change(|plugins| plugins.iter().any(is_other)) {
            return Err(PluginError::new("from another source"));
        }
        Ok(())
    }

    /// Refuses when someone else's plugin called `name` is there and the Hub's is not.
    fn refuse_lone_other(&self, name: &str) -> Result<(), PluginError> {
        let has = |ours: bool| {
            let is_it = |p: &Found| p.name.eq_ignore_ascii_case(name) && p.ours == ours;
            self.change(|plugins| plugins.iter().any(is_it))
        };
        match has(false) && !has(true) {
            true => Err(PluginError::new("from another source")),
            false => Ok(()),
        }
    }

    /// The marker a copy of what the store holds has.
    fn packed(&self, hub: Hub<'_>, name: &str) -> Option<Marker> {
        let marker = Marker::read(&hub.store.join("plugins").join(name));
        marker.filter(|_| self.keeps_copy())
    }

    fn of(&self, name: &str) -> (String, String) {
        (self.kind.clone(), name.to_string())
    }

    /// Leaves of the user's own plugin what a failed installation is to leave.
    fn break_own(&self, name: &str) {
        let of = self.of(name);
        let broken = self.fakes.with(|f| f.broken.get(&self.kind).cloned());
        match broken {
            Some(Some(files)) => {
                self.fakes.with(|f| f.files.insert(of, files));
            }
            Some(None) => self.change(|plugins| plugins.retain(|p| p.name != name || p.ours)),
            None => {}
        }
    }

    fn turn_off_own(&self, name: &str) {
        let is_gone = self.is_in(|f| &f.without_off);
        self.change(|plugins| {
            if is_gone {
                plugins.retain(|p| p.name != name || !p.ours);
            }
            let own = plugins.iter_mut().filter(|p| p.name == name && p.ours);
            own.for_each(|plugin| plugin.enabled = false);
        });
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

    fn stamp(&self, _ctx: AgentCtx<'_>) -> Option<Stamp> {
        self.fakes.with(|f| f.stamps.get(&self.kind).cloned())
    }

    fn turn_on<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        reinstall: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let what = match reinstall {
                true => format!("{name} reinstall"),
                false => name.to_string(),
            };
            self.call("turn_on", &what).await?;
            let in_store = package::installed(hub.store)
                .into_iter()
                .find(|plugin| plugin.marker.plugin == name);
            let in_store = in_store.ok_or_else(|| PluginError::new("not in the store"))?;
            let packed = self.packed(hub, name);
            self.change(|plugins| {
                if plugins.iter().any(|p| p.name == name && !p.ours) {
                    return Err(PluginError::new("installed from another marketplace"));
                }
                match plugins.iter_mut().find(|p| p.name == name) {
                    Some(plugin) => {
                        plugin.enabled = true;
                        if reinstall {
                            plugin.version = in_store.version;
                            plugin.packed = packed;
                        }
                    }
                    None => plugins.push(Found {
                        marketplace: Some(hub.market.to_string()),
                        version: in_store.version,
                        packed,
                        ..found(name, true, true)
                    }),
                }
                Ok(())
            })
        })
    }

    fn keeps_copy(&self) -> bool {
        self.is_in(|f| &f.keeping)
    }

    fn one_per_name(&self) -> bool {
        self.is_in(|f| &f.by_name)
    }

    fn has_saved_data(&self, _ctx: AgentCtx<'_>, name: &str, marketplace: &str) -> bool {
        let data = (self.kind.clone(), name.into(), marketplace.into());
        self.fakes.with(|f| f.with_data.contains(&data))
    }

    fn install_copy<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            if let Err(e) = self.call("install_copy", name).await {
                self.break_own(name);
                return Err(e);
            }
            let mut installed = package::installed(hub.store).into_iter();
            let in_store = installed.find(|plugin| plugin.marker.plugin == name);
            let in_store = in_store.ok_or_else(|| PluginError::new("not in the store"))?;
            let packed = self.packed(hub, name);
            let turns_on = self.is_in(|f| &f.turned_on);
            let by_name = self.one_per_name();
            self.change(|plugins| {
                let is_replaced = |p: &Found| p.name == name && (p.ours || by_name);
                let was_on = plugins.iter().find(|p| is_replaced(p));
                let enabled = turns_on || was_on.is_none_or(|plugin| plugin.enabled);
                plugins.retain(|p| !is_replaced(p));
                plugins.push(Found {
                    marketplace: Some(hub.market.to_string()),
                    version: in_store.version,
                    packed,
                    ..found(name, true, enabled)
                });
            });
            let of = self.of(name);
            self.fakes.with(|f| f.files.remove(&of));
            self.pass("install_copy done").await
        })
    }

    fn remove_own<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        name: &'a str,
        marketplace: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let what = format!("{name} {marketplace}");
            self.call("remove_own", &what).await?;
            if self.one_per_name() {
                return Err(PluginError::new("not supported"));
            }
            self.change(|plugins| {
                plugins.retain(|p| {
                    p.ours || p.name != name || p.marketplace.as_deref() != Some(marketplace)
                });
            });
            self.pass("remove_own done").await
        })
    }

    fn list_project<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        root: &'a Path,
    ) -> BoxFuture<'a, Result<Vec<ProjectCopy>, PluginError>> {
        Box::pin(async {
            self.call("list_project", "").await?;
            Ok(self.fakes.in_project(&self.kind, root))
        })
    }

    fn remove_project_copy<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        root: &'a Path,
        name: &'a str,
        marketplace: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let what = format!("{name} {marketplace}");
            self.call("remove_project", &what).await?;
            let place = (self.kind.clone(), dir_key(root));
            self.fakes.with(|f| {
                let copies = f.in_projects.entry(place).or_default();
                copies.retain(|ProjectCopy { found, .. }| {
                    found.name != name || found.marketplace.as_deref() != Some(marketplace)
                });
            });
            self.pass("remove_project done").await
        })
    }

    /// `compare` when it is not to be kept.
    fn back_up<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        name: &'a str,
        to: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let is_kept = to.file_name().unwrap() == name;
            let method = if is_kept { "back_up" } else { "compare" };
            self.call(method, name).await?;
            if to.exists() {
                return Ok(());
            }
            if !self.change(|plugins| plugins.iter().any(|p| p.name == name)) {
                return Err(PluginError::new("not there"));
            }
            let temp = to.with_file_name(".tmp-back-up");
            for (rel, text) in self.fakes.files(&self.kind, name) {
                write(&temp, &rel, &text);
            }
            fs::rename(&temp, to).unwrap();
            self.pass(&format!("{method} done")).await
        })
    }

    fn version_in(&self, folder: &Path) -> Option<String> {
        let text = fs::read(folder.join("plugin.json")).ok()?;
        let manifest: Value = serde_json::from_slice(&text).ok()?;
        manifest["version"].as_str().map(str::to_string)
    }

    fn put_back<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        name: &'a str,
        from: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.call("put_back", name).await?;
            let files = read_files(from);
            assert!(!files.is_empty(), "no backup in {}", from.display());
            let of = self.of(name);
            self.fakes.with(|f| f.files.insert(of, files));
            let version = self.version_in(from);
            self.change(|plugins| {
                // What is there stays off; what is installed anew is on.
                let was_on = plugins.iter().find(|p| p.name == name);
                let on = was_on.is_none_or(|p| p.enabled);
                plugins.retain(|p| p.name != name);
                let version = version.as_deref().unwrap_or("1.0.0");
                plugins.push(own(name, None, version, on));
            });
            self.pass("put_back done").await
        })
    }

    fn set_on<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        name: &'a str,
        on: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.call("set_on", &format!("{name} {on}")).await?;
            self.refuse_other(name)?;
            if on {
                self.change(|plugins| {
                    let own = plugins.iter_mut().find(|p| p.name == name && p.ours);
                    let own = own.ok_or_else(|| PluginError::new("not installed"))?;
                    own.enabled = true;
                    Ok(())
                })?;
            } else {
                self.turn_off_own(name);
            }
            self.pass("set_on done").await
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
            self.refuse_lone_other(name)?;
            self.refuse_other(name)?;
            self.turn_off_own(name);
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
            self.refuse_other(name)?;
            self.change(|plugins| plugins.retain(|p| p.name != name || !p.ours));
            Ok(())
        })
    }

    fn uses_folders(&self) -> bool {
        self.is_in(|f| &f.with_folders)
    }

    /// Notes the call, and writes a `plugin.json` even when it is to fail.
    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        let name = dir.file_name().unwrap().to_str().unwrap();
        fs::write(dir.join("plugin.json"), "{}").unwrap();
        self.fakes.with(|f| {
            f.calls.push(format!("{} convert {name}", self.kind));
            f.converted.push(final_dir.to_path_buf());
        });
        self.outcome(&format!("{} convert", self.kind))
    }

    /// What the test has set, and else what the project's real files say.
    fn excluded(&self, cwd: &Path, top: &Path) -> Vec<String> {
        let excluded = self.fakes.with(|f| f.excluded.get(&self.kind).cloned());
        excluded.unwrap_or_else(|| self.real().excluded(cwd, top))
    }

    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        if let Err(e) = self.outcome(&format!("{} plan_project", self.kind)) {
            return Err(match e.message.as_str() {
                "busy" => ProjectProblem::Busy,
                "link" => ProjectProblem::Link,
                why => ProjectProblem::failed(why),
            });
        }
        self.real().plan_project(at, switches, before)
    }

    /// One that is to fail ends as a core does that stops right after it; with `busy` to fail,
    /// somebody else keeps changing the file.
    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        if self.outcome(&format!("{} busy", self.kind)).is_err() {
            return Err(NotWritten {
                problem: ProjectProblem::Busy,
                written: Box::new(before.clone()),
            });
        }
        let written = self.real().write_project(at, switches, before);
        if let Err(e) = self.outcome(&format!("{} write_project", self.kind)) {
            panic!("{e}");
        }
        written
    }

    fn is_untrusted(&self, ctx: AgentCtx<'_>, root: &Path) -> bool {
        self.real().is_untrusted(ctx, root)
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
        from_other_hub: false,
        packed: None,
        error: None,
    }
}

/// A plugin of the user's own from `marketplace`, which an agent that goes by name alone does not
/// say.
pub fn own(name: &str, marketplace: Option<&str>, version: &str, enabled: bool) -> Found {
    Found {
        marketplace: marketplace.map(str::to_string),
        version: Some(version.to_string()),
        ..found(name, false, enabled)
    }
}

/// What the Hub knows of its plugins, without asking an agent.
pub const LIST: &str = "/api/plugins/hub";
pub const JOBS: &str = "/api/plugins/jobs";
pub const CHECK: &str = "/api/plugins/check";
pub const MARKETPLACES: &str = "/api/plugins/marketplaces";
pub const INSTALLED: &str = "/api/plugins/installed";
pub const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
pub const SKILL: &str = "---\nname: a\n---\nDo it.\n";

/// A core with a password, and the cookie of a browser signed in to it.
pub fn core() -> (TestCore, String) {
    core_with(|_| {})
}

pub fn core_with(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    let mut c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    configure(&mut c);
    c.restart();
    let cookie = sign_in(&c);
    (c, cookie)
}

/// A core whose git waits until [`open`] is called.
pub fn core_with_waiting_git(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    core_with(|c| {
        c.git = Some(waiting_git(c, &gate(c)));
        configure(c);
    })
}

pub fn gate(c: &TestCore) -> PathBuf {
    c.dir.path().join("gate")
}

pub fn open(c: &TestCore) {
    fs::write(gate(c), "").unwrap();
}

pub fn jobs(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", JOBS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["jobs"].as_array().unwrap().clone()
}

pub fn job(c: &TestCore, cookie: &str, id: &str) -> Option<Value> {
    jobs(c, cookie).into_iter().find(|job| job["id"] == id)
}

pub fn post_marketplace(c: &TestCore, cookie: &str, url: &str) -> Resp {
    let body = json!({ "url": url }).to_string();
    browser(c, cookie, "POST", MARKETPLACES, Some(&body))
}

/// The id of the job a request started.
pub fn started(r: &Resp) -> String {
    assert_eq!(r.status, 202, "{}", r.body);
    let body = r.json();
    let id = body["job"].as_str().unwrap();
    assert_eq!(body, json!({ "job": id }));
    id.to_string()
}

/// Waits until the job ended; how it failed, or `None` when it worked.
pub fn ended(c: &TestCore, cookie: &str, id: &str) -> Option<Value> {
    let mut found = None;
    // Not `wait_until`: every look is a connection, and Windows runs out of them.
    eventually(Duration::from_secs(20), "the job to end", || {
        found = job(c, cookie, id);
        found.as_ref().is_none_or(|job| job["state"] == "failed")
    });
    found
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

pub fn names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let name = |e: std::io::Result<fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
    let mut names: Vec<String> = entries.map(name).collect();
    names.sort();
    names
}

/// The core's events from the start of its run; the `hello` read.
pub fn events(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Every event sent so far and not read yet.
pub fn sent(c: &TestCore, socket: &mut Socket) -> Vec<Value> {
    c.sessions().publish("test.marker", None, json!({}));
    let mut events = Vec::new();
    loop {
        let event = next(socket);
        if event["type"] == "test.marker" {
            return events;
        }
        events.push(event);
    }
}

pub fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

pub fn refresh(c: &TestCore, cookie: &str, id: &str) -> Resp {
    let path = format!("{MARKETPLACES}/{id}/refresh");
    browser(c, cookie, "POST", &path, Some("{}"))
}

pub fn list(c: &TestCore, cookie: &str) -> Value {
    let r = browser(c, cookie, "GET", LIST, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// What the agent with the id `agent`, which is asked, has beside the Hub's plugins.
pub fn outside(c: &TestCore, cookie: &str, agent: &str) -> Value {
    let path = format!("/api/plugins/outside/{agent}");
    let r = browser(c, cookie, "GET", &path, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// The row of the plugin `name`.
pub fn row(list: &Value, name: &str) -> Value {
    let rows = list["plugins"].as_array().unwrap();
    let mut rows = rows.iter().filter(|row| row["name"] == name);
    let row = rows.next().unwrap_or_else(|| panic!("no {name} in {list}"));
    assert!(rows.next().is_none(), "two {name} in {list}");
    row.clone()
}

/// How the plugin `name` is set in each agent, in the order of the agents.
pub fn states(list: &Value, name: &str) -> Vec<String> {
    let row = row(list, name);
    let agents = row["agents"].as_array().unwrap();
    let all = list["agents"].as_array().unwrap();
    assert_eq!(agents.len(), all.len());
    for (state, agent) in agents.iter().zip(all) {
        assert_eq!(state["id"], agent["id"]);
    }
    let text = |state: &Value| state["state"].as_str().unwrap().to_string();
    agents.iter().map(text).collect()
}

/// Registers the agent `name` of `kind`; its id.
pub fn agent(c: &TestCore, kind: &str, name: &str, dir: Option<&Path>) -> String {
    let body = json!({ "kind": kind, "dir": dir, "name": name }).to_string();
    let r = with_token(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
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
    let fake = FakePlugins::default();
    let (c, cookie) = core_with(|c| {
        c.plugin_drivers = Some(fake.drivers());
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

/// A plugin's files, but for its skill.
pub type More = &'static [(&'static str, &'static str)];

/// Its extras, or whatever else stops each from being installed.
pub const CANNOT: [(&str, More, &str); 7] = [
    (
        "with-agents",
        &[("skills/a/SKILL.md", SKILL), ("agents/x.md", "x")],
        "extras",
    ),
    (
        "needs-settings",
        &[("skills/a/SKILL.md", SKILL)],
        "settings",
    ),
    (
        "needs-others",
        &[("skills/a/SKILL.md", SKILL)],
        "dependencies",
    ),
    ("empty", &[("README.md", "x")], "empty"),
    ("npm", &[], "source"),
    ("missing", &[], "unreadable"),
    ("taken", &[("skills/a/SKILL.md", SKILL)], "same_name"),
];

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

/// A folder of the repository at `dir` as git spells it, which the core goes by: the temporary
/// folder can have a short name on Windows.
pub fn as_git_says(dir: &Path, which: &str) -> PathBuf {
    let said = sh(dir, &["rev-parse", "--path-format=absolute", which]);
    hub_platform::normalize_dir(&said, Path::new("/")).unwrap()
}

/// A link at `at` to the folder `target`: on Windows a junction, which needs no right.
pub fn link(target: &Path, at: &Path) {
    #[cfg(windows)]
    {
        let mut make = std::process::Command::new("cmd");
        let paths = [at, target].map(|path| path.to_str().unwrap().replace('/', "\\"));
        let made = make.args(["/d", "/c", "mklink", "/J"]).args(paths).output();
        assert!(made.unwrap().status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
}
