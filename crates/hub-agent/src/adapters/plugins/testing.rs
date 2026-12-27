//! What the plugin tests of the adapters share: an account and a Hub in folders of their own,
//! and a fake CLI whose plugins change as it is told to.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_platform::testing::{
    CliScript, Recording, StateRule, read_runs, write_recording_cli, write_state_cli,
};
use tempfile::TempDir;

use super::{CHANGE_LIMIT, LIST_LIMIT, too_slow};
use crate::plugins::{
    Found, Hub, Marker, NotWritten, Plan, PluginError, ProjectAt, ProjectCopy, ProjectProblem,
    Written,
};
use crate::session::AgentCtx;
use crate::{AgentEnv, AgentKind};

pub const HUB_ID: &str = "01JHUB0000000000000A1B2C3";
pub const MARKET: &str = "alweice-hub-a1b2c3";
pub const DEMO: &str = "demo@alweice-hub-a1b2c3";

/// An agent account of `kind` on a temporary disk. `bin` is the whole PATH, so no real CLI is
/// found.
pub struct Rig {
    pub kind: &'static dyn AgentKind,
    pub dir: TempDir,
    pub bin: PathBuf,
    pub store: PathBuf,
    pub work: PathBuf,
    env: AgentEnv,
    /// The account's folder; `None` for the default one.
    pub account: Option<PathBuf>,
}

impl Rig {
    pub fn new(kind: &'static dyn AgentKind) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        let store = dir.path().join("data/plugins/store");
        for folder in [&home, &bin, &store.join("plugins/demo")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let env = AgentEnv {
            home,
            search_path: Some(bin.clone().into_os_string()),
        };
        Rig {
            kind,
            work: dir.path().join("data/plugins/work"),
            dir,
            bin,
            store,
            env,
            account: None,
        }
    }

    /// A file that is part of the fake's state.
    pub fn state(&self, name: &str) -> PathBuf {
        self.dir.path().join("state").join(name)
    }

    pub fn set_state(&self, names: &[&str]) {
        let _ = std::fs::remove_dir_all(self.dir.path().join("state"));
        std::fs::create_dir_all(self.dir.path().join("state")).unwrap();
        for name in names {
            std::fs::write(self.state(name), "").unwrap();
        }
    }

    pub fn cli(&self, rules: &[StateRule]) -> PathBuf {
        write_state_cli(&self.bin, self.kind.executable(), rules).unwrap()
    }

    pub fn ctx(&self) -> AgentCtx<'_> {
        AgentCtx {
            env: &self.env,
            dir: self.account.as_deref(),
        }
    }

    pub fn hub(&self) -> Hub<'_> {
        Hub {
            id: HUB_ID,
            market: MARKET,
            store: &self.store,
            work: &self.work,
        }
    }

    pub async fn list(&self) -> Result<Vec<Found>, PluginError> {
        self.kind.plugins().list(self.ctx(), self.hub()).await
    }

    pub async fn turn_on(&self, reinstall: bool) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver
            .turn_on(self.ctx(), self.hub(), "demo", reinstall)
            .await
    }

    pub async fn turn_off(&self) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver.turn_off(self.ctx(), self.hub(), "demo").await
    }

    pub async fn remove(&self) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver.remove(self.ctx(), self.hub(), "demo").await
    }

    pub async fn install_copy(&self) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver.install_copy(self.ctx(), self.hub(), "demo").await
    }

    pub async fn set_on(&self, on: bool) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver.set_on(self.ctx(), self.hub(), "demo", on).await
    }

    /// Removes the `demo` of the marketplace `team`.
    pub async fn remove_own(&self) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver
            .remove_own(self.ctx(), self.hub(), "demo", "team")
            .await
    }

    /// Where [`Rig::back_up`] puts `demo`.
    pub fn backup(&self) -> PathBuf {
        self.dir.path().join("data/backups/demo")
    }

    pub async fn back_up(&self) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver.back_up(self.ctx(), "demo", &self.backup()).await
    }

    pub async fn put_back(&self) -> Result<(), PluginError> {
        let driver = self.kind.plugins();
        driver
            .put_back(self.ctx(), self.hub(), "demo", &self.backup())
            .await
    }

    /// The Hub's `demo` as it is listed.
    pub async fn found(&self) -> Option<Found> {
        let found = self.list().await.unwrap();
        found.into_iter().find(|p| p.ours && p.name == "demo")
    }

    /// The plugins called `demo` that are not this Hub's.
    pub async fn others(&self) -> Vec<Found> {
        let mut found = self.list().await.unwrap();
        found.retain(|p| !p.ours && p.name == "demo");
        found
    }

    /// The marker of `demo` in the store.
    pub fn store_marker(&self) -> Marker {
        Marker::read(&self.store.join("plugins/demo")).unwrap()
    }

    /// Whether the Hub's `demo` is on; `None` when it is not installed.
    pub async fn demo(&self) -> Option<bool> {
        self.found().await.map(|p| p.enabled)
    }

    /// The arguments of each run since `before` runs, as one text, with `<store>` for the
    /// store's path.
    pub fn commands(&self, cli: &Path, before: usize) -> Vec<String> {
        let store = self.store.to_str().unwrap();
        runs(cli)[before..]
            .iter()
            .map(|run| run.args.join(" ").replace(store, "<store>"))
            .collect()
    }
}

pub fn runs(cli: &Path) -> Vec<Recording> {
    read_runs(cli).unwrap()
}

/// A file of the kind's recorded output.
pub fn fixture(path: &str) -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::read_to_string(folder.join(path)).unwrap()
}

pub fn assert_same_folder(a: &Path, b: &Path) {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap();
    assert_eq!(real(a), real(b));
}

/// Asserts that `call` is still waiting just before `limit` and gives up at it. The clock must be
/// paused.
async fn gives_up_at<T: std::fmt::Debug>(
    limit: Duration,
    call: impl Future<Output = Result<T, PluginError>>,
) {
    tokio::pin!(call);
    let almost = limit - Duration::from_secs(1);
    tokio::select! {
        biased;
        result = &mut call => panic!("ended before its limit: {result:?}"),
        () = tokio::time::advance(almost) => {}
    }
    // Past it, not onto it: Tokio rounds a timer up to the next millisecond.
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(call.await.unwrap_err(), too_slow(limit));
}

/// Every call of a kind whose CLI never ends gives up at its limit. `prepare` puts into the
/// account what the calls need to get as far as the CLI.
pub async fn check_limits(
    kind: &'static dyn AgentKind,
    lists_with_the_cli: bool,
    prepare: impl FnOnce(&Rig),
) {
    let rig = Rig::new(kind);
    prepare(&rig);
    let stuck = CliScript {
        stay_after_eof: true,
        ..CliScript::default()
    };
    write_recording_cli(&rig.bin, kind.executable(), &stuck).unwrap();
    tokio::time::pause();
    gives_up_at(CHANGE_LIMIT, rig.turn_on(true)).await;
    if lists_with_the_cli {
        gives_up_at(LIST_LIMIT, rig.list()).await;
    }
    gives_up_at(CHANGE_LIMIT, rig.turn_off()).await;
    gives_up_at(CHANGE_LIMIT, rig.remove()).await;
    gives_up_at(CHANGE_LIMIT, rig.install_copy()).await;
    gives_up_at(CHANGE_LIMIT, rig.set_on(false)).await;
    if kind.plugins().one_per_name() {
        gives_up_at(CHANGE_LIMIT, rig.put_back()).await;
    } else {
        gives_up_at(CHANGE_LIMIT, rig.remove_own()).await;
    }
}

/// A project, and the account and the Hub of a [`Rig`].
pub struct ProjectRig {
    pub rig: Rig,
    pub root: PathBuf,
    /// Where the folders `on/<name>` are.
    pub folders: PathBuf,
    pub tracked: BTreeSet<String>,
}

impl ProjectRig {
    pub fn new(kind: &'static dyn AgentKind) -> ProjectRig {
        let rig = Rig::new(kind);
        let root = rig.dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        ProjectRig {
            folders: rig.dir.path().join("data/plugins/projects"),
            root,
            tracked: BTreeSet::new(),
            rig,
        }
    }

    pub fn put(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The file `rel` in the project; `None` when it is not there.
    pub fn text(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(rel)).ok()
    }

    pub fn names_in(&self, rel: &str) -> Vec<String> {
        let entries = std::fs::read_dir(self.root.join(rel)).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<String> = names.collect();
        names.sort();
        names
    }

    pub async fn list(&self) -> Result<Vec<ProjectCopy>, PluginError> {
        let (rig, root) = (&self.rig, &self.root);
        let driver = rig.kind.plugins();
        driver.list_project(rig.ctx(), rig.hub(), root).await
    }

    /// Removes the `demo` of the marketplace `team`.
    pub async fn remove_copy(&self) -> Result<(), PluginError> {
        let (rig, root) = (&self.rig, &self.root);
        let driver = rig.kind.plugins();
        driver
            .remove_project_copy(rig.ctx(), rig.hub(), root, "demo", "team")
            .await
    }

    fn with<T>(&self, f: impl FnOnce(ProjectAt<'_>) -> T) -> T {
        f(ProjectAt {
            root: &self.root,
            hub: self.rig.hub(),
            folders: &self.folders,
            accounts: &[self.rig.ctx()],
            tracked: &self.tracked,
        })
    }

    pub fn plan(
        &self,
        switches: &[(&str, bool)],
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        let switches = switches.iter().map(|(name, on)| (name.to_string(), *on));
        let switches = switches.collect();
        let driver = self.rig.kind.plugins();
        self.with(|at| driver.plan_project(at, &switches, before))
    }

    pub fn try_write(
        &self,
        switches: &[(&str, bool)],
        before: &Written,
    ) -> Result<Written, NotWritten> {
        let switches = switches.iter().map(|(name, on)| (name.to_string(), *on));
        let switches = switches.collect();
        let driver = self.rig.kind.plugins();
        self.with(|at| driver.write_project(at, &switches, before))
    }

    /// Writes, which works, changes `paths`, and has nothing left to do then.
    pub fn write(&self, switches: &[(&str, bool)], before: &Written, paths: &[&str]) -> Written {
        let plan = self.plan(switches, before).unwrap();
        assert_eq!(plan.problem, None);
        assert_eq!(plan.paths, paths.iter().map(|p| p.to_string()).collect());
        let written = self.try_write(switches, before).unwrap();
        assert_eq!(written, plan.written);
        let files = crate::adapters::testing::tree(&self.root);
        let again = self.plan(switches, &written).unwrap();
        let nothing = Plan {
            written: written.clone(),
            ..Plan::default()
        };
        assert_eq!(again, nothing);
        let times = |files: &std::collections::BTreeMap<PathBuf, _>| -> Vec<_> {
            let modified = |path| std::fs::metadata(path).unwrap().modified().unwrap();
            files.keys().map(modified).collect()
        };
        let before = times(&files);
        assert_eq!(self.try_write(switches, &written).unwrap(), written);
        assert_eq!(crate::adapters::testing::tree(&self.root), files);
        assert_eq!(times(&files), before);
        written
    }
}
