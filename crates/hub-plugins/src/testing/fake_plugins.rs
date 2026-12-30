use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hub_agent_base::Kinds;
use hub_agent_base::plugins::{
    Found, Hub, Marker, NotWritten, Plan, PluginDriver, PluginError, ProjectAt, ProjectCopy,
    ProjectProblem, Stamp, Written,
};
use hub_agent_base::quota::BoxFuture;
use hub_agent_base::session::AgentCtx;
use hub_base::testing::files_under;
use hub_platform::dir_key;
use serde_json::Value;
use tokio::sync::Semaphore;

use super::helpers::write;
use crate::package;
use crate::service::PluginDrivers;

#[derive(Clone, Default)]
pub struct FakePlugins(Arc<Mutex<Fakes>>);

#[derive(Default)]
struct Fakes {
    plugins: HashMap<String, Vec<Found>>,
    in_projects: HashMap<(String, String), Vec<ProjectCopy>>,
    calls: Vec<String>,
    failing: HashMap<String, (String, Option<usize>)>,
    held: HashMap<String, Arc<Semaphore>>,
    waited: HashSet<String>,
    keeping: HashSet<String>,
    turned_on: HashSet<String>,
    without_off: HashSet<String>,
    unusable: HashSet<(String, String)>,
    with_folders: HashSet<String>,
    by_name: HashSet<String>,
    files: HashMap<(String, String), Files>,
    broken: HashMap<String, Option<Files>>,
    with_data: HashSet<(String, String, String)>,
    converted: Vec<PathBuf>,
    stamps: HashMap<String, Stamp>,
    excluded: HashMap<String, Vec<String>>,
}

pub type Files = BTreeMap<String, String>;

pub fn some_files() -> Files {
    let files = [("plugin.json", "{}"), ("skills/a/SKILL.md", "own")];
    files.map(|(rel, text)| (rel.into(), text.into())).into()
}

pub fn read_files(root: &Path) -> Files {
    let files = files_under(root).into_iter().map(|path| {
        let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        (rel.replace('\\', "/"), text)
    });
    files.collect()
}

impl FakePlugins {
    pub fn drivers(&self, kinds: Kinds) -> PluginDrivers {
        let fakes = self.clone();
        PluginDrivers(Arc::new(move |kind: &str| {
            Arc::new(FakeDriver {
                kind: kind.to_string(),
                kinds: kinds.clone(),
                fakes: fakes.clone(),
            })
        }))
    }

    fn with<T>(&self, f: impl FnOnce(&mut Fakes) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }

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

    pub fn put(&self, kind: &str, plugin: Found) {
        self.with(|f| f.plugins.entry(kind.into()).or_default().push(plugin));
    }

    pub fn take(&self, kind: &str, name: &str) {
        self.with(|f| f.plugins.get_mut(kind).unwrap().retain(|p| p.name != name));
    }

    pub fn with_only_ours(&self, kind: &str, name: &str) {
        self.with(|f| {
            let plugins = f.plugins.get_mut(kind).unwrap();
            plugins.retain(|p| p.name != name || p.ours);
        });
    }

    pub fn with_only_own(&self, kind: &str, name: &str) {
        self.with(|f| {
            let plugins = f.plugins.get_mut(kind).unwrap();
            plugins.retain(|p| p.name != name || !p.ours);
        });
    }

    pub fn put_in_project(&self, kind: &str, root: &Path, copy: ProjectCopy) {
        let place = (kind.to_string(), dir_key(root));
        self.with(|f| f.in_projects.entry(place).or_default().push(copy));
    }

    pub fn clear_project(&self, kind: &str, root: &Path) {
        let place = (kind.to_string(), dir_key(root));
        self.with(|f| f.in_projects.remove(&place));
    }

    pub fn in_project(&self, kind: &str, root: &Path) -> Vec<ProjectCopy> {
        let place = (kind.to_string(), dir_key(root));
        self.with(|f| f.in_projects.get(&place).cloned().unwrap_or_default())
    }

    pub fn ours(&self, kind: &str, name: &str) -> Option<bool> {
        let plugins = self.plugins(kind);
        let ours = plugins.iter().find(|p| p.name == name && p.ours);
        ours.map(|plugin| plugin.enabled)
    }

    pub fn plugins(&self, kind: &str) -> Vec<Found> {
        self.with(|f| f.plugins.get(kind).cloned().unwrap_or_default())
    }

    pub fn calls(&self) -> Vec<String> {
        self.with(|f| f.calls.clone())
    }

    pub fn fail(&self, kind: &str, method: &str, message: &str) {
        self.with(|f| {
            f.failing
                .insert(format!("{kind} {method}"), (message.into(), None))
        });
    }

    pub fn fail_times(&self, kind: &str, method: &str, message: &str, times: usize) {
        self.with(|f| {
            f.failing
                .insert(format!("{kind} {method}"), (message.into(), Some(times)))
        });
    }

    pub fn break_own(&self, kind: &str, files: Option<Files>) {
        self.with(|f| f.broken.insert(kind.into(), files));
    }

    pub fn set_files(&self, kind: &str, name: &str, files: Files) {
        self.with(|f| f.files.insert((kind.into(), name.into()), files));
    }

    pub fn files(&self, kind: &str, name: &str) -> Files {
        let files = self.with(|f| f.files.get(&(kind.into(), name.into())).cloned());
        files.unwrap_or_else(some_files)
    }

    pub fn mend(&self, kind: &str, method: &str) {
        self.with(|f| f.failing.remove(&format!("{kind} {method}")));
    }

    pub fn keep_copies(&self, kind: &str) {
        self.with(|f| f.keeping.insert(kind.into()));
    }

    /// Installing a copy turns it on, as Codex does.
    pub fn turn_on_copies(&self, kind: &str) {
        self.keep_copies(kind);
        self.with(|f| f.turned_on.insert(kind.into()));
    }

    /// What is off is not installed, as agy does.
    pub fn have_no_off(&self, kind: &str) {
        self.keep_copies(kind);
        self.use_folders(kind);
        self.with(|f| f.without_off.insert(kind.into()));
    }

    pub fn have_one_per_name(&self, kind: &str) {
        self.have_no_off(kind);
        self.with(|f| f.by_name.insert(kind.into()));
    }

    pub fn save_data(&self, kind: &str, name: &str, marketplace: &str) {
        let data = (kind.into(), name.into(), marketplace.into());
        self.with(|f| f.with_data.insert(data));
    }

    pub fn hold(&self, kind: &str, method: &str) -> Arc<Semaphore> {
        let permits = Arc::new(Semaphore::new(0));
        let call = format!("{kind} {method}");
        self.with(|f| {
            f.waited.remove(&call);
            f.held.insert(call, permits.clone())
        });
        permits
    }

    pub fn has_waited(&self, kind: &str, method: &str) -> bool {
        self.with(|f| f.waited.contains(&format!("{kind} {method}")))
    }

    pub fn cannot_use(&self, kind: &str, server: &str) {
        self.with(|f| f.unusable.insert((kind.into(), server.into())));
    }

    pub fn use_folders(&self, kind: &str) {
        self.with(|f| f.with_folders.insert(kind.into()));
    }

    pub fn converted(&self) -> Vec<PathBuf> {
        self.with(|f| f.converted.clone())
    }

    pub fn set_stamp(&self, kind: &str, stamp: Stamp) {
        self.with(|f| f.stamps.insert(kind.into(), stamp));
    }

    pub fn exclude(&self, kind: &str, names: &[&str]) {
        let names = names.iter().map(|name| name.to_string()).collect();
        self.with(|f| f.excluded.insert(kind.into(), names));
    }
}

struct FakeDriver {
    kind: String,
    kinds: Kinds,
    fakes: FakePlugins,
}

impl FakeDriver {
    async fn call(&self, method: &str, name: &str) -> Result<(), PluginError> {
        let call = format!("{} {method} {name}", self.kind);
        self.fakes
            .with(|f| f.calls.push(call.trim_end().to_string()));
        self.pass(method).await
    }

    async fn pass(&self, method: &str) -> Result<(), PluginError> {
        let call = format!("{} {method}", self.kind);
        let held = self.fakes.with(|f| f.held.get(&call).cloned());
        if let Some(held) = held {
            self.fakes.with(|f| f.waited.insert(call.clone()));
            held.acquire().await.unwrap().forget();
        }
        self.outcome(&call)
    }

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

    fn real(&self) -> &'static dyn PluginDriver {
        self.kinds.find(&self.kind).unwrap().plugins()
    }

    fn is_in(&self, kinds: impl FnOnce(&Fakes) -> &HashSet<String>) -> bool {
        self.fakes.with(|f| kinds(f).contains(&self.kind))
    }

    fn refuse_other(&self, name: &str) -> Result<(), PluginError> {
        let is_other = |p: &Found| p.name == name && !p.ours;
        if self.one_per_name() && self.change(|plugins| plugins.iter().any(is_other)) {
            return Err(PluginError::new("from another source"));
        }
        Ok(())
    }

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

    fn packed(&self, hub: Hub<'_>, name: &str) -> Option<Marker> {
        let marker = Marker::read(&hub.store.join("plugins").join(name));
        marker.filter(|_| self.keeps_copy())
    }

    fn of(&self, name: &str) -> (String, String) {
        (self.kind.clone(), name.to_string())
    }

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

    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        let name = dir.file_name().unwrap().to_str().unwrap();
        fs::write(dir.join("plugin.json"), "{}").unwrap();
        self.fakes.with(|f| {
            f.calls.push(format!("{} convert {name}", self.kind));
            f.converted.push(final_dir.to_path_buf());
        });
        self.outcome(&format!("{} convert", self.kind))
    }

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

pub fn own(name: &str, marketplace: Option<&str>, version: &str, enabled: bool) -> Found {
    Found {
        marketplace: marketplace.map(str::to_string),
        version: Some(version.to_string()),
        ..found(name, false, enabled)
    }
}
