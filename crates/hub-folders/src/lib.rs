use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{Notify, Semaphore, watch};

use hub_base::log::Log;
use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};
use hub_base::store::Migration;
use hub_base::{Db, Part, PartEnv};

mod api;
mod changes;
mod compared;
mod counted;
mod db;
mod diff;
mod fetch;
mod followed;
mod hooks;
mod patch;
pub mod probe;
mod reader;
#[cfg(test)]
mod rig;
mod state;
mod status;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod turns;
mod untracked;

pub use hooks::Hooks;
pub use state::FoldersState;

use followed::Place;
use probe::{Probe, dot_git_above, read_head};

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 7,
    sql: include_str!("../migrations/0007_folders.sql"),
}];

pub fn rules() -> Vec<PathRule> {
    [Exact("/api/git"), Prefix("/api/git/")]
        .map(|path| PathRule {
            forward: Forward::BrowserOnly,
            ..PathRule::new(path)
        })
        .to_vec()
}

pub struct Deps {
    pub folders: Arc<Folders>,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<FoldersState>, String> {
    let state = FoldersState::new(env, deps.folders, &hooks);
    let stopped = state.clone();
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(move || Box::pin(async move { stopped.stop().await })),
    })
}

pub const POLL_EVERY: Duration = Duration::from_secs(2);

const UNREADABLE_ROUNDS: u32 = 15;

const PROBES_AT_ONCE: usize = 4;

/// git passes over a `.git` that `git init` is still writing, and over a broken one, which may
/// never become a repo.
const UNUSED_GIT_ROUNDS: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    pub key: String,
    pub kind: FolderKind,
    pub repo: Option<RepoView>,
    pub subpath: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub git_error: Option<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    Main,
    Worktree,
    Plain,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoView {
    pub key: String,
    pub name: String,
    pub root: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub key: String,
    pub name: String,
    /// The folder itself when it was reached through a link into the work tree: agy then reads
    /// only the files of that folder and looks at none above it.
    pub top: PathBuf,
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub name: String,
    pub root: PathBuf,
    pub is_repo: bool,
}

impl Listed {
    fn of(entry: &Entry) -> Option<Listed> {
        match (&entry.view.repo, entry.view.kind) {
            (_, FolderKind::Unknown) => None,
            (Some(repo), _) => Some(Listed {
                key: repo.key.clone(),
                name: repo.name.clone(),
                root: PathBuf::from(&repo.root),
                is_repo: true,
            }),
            (None, _) => {
                let Project {
                    key, name, root, ..
                } = Project::alone(&entry.cwd);
                Some(Listed {
                    key,
                    name,
                    root,
                    is_repo: false,
                })
            }
        }
    }
}

impl Project {
    fn in_repo(cwd: &Path, repo: &RepoView, subpath: Option<&str>) -> Project {
        let top = match subpath {
            Some(subpath) => top_above(cwd, subpath).unwrap_or(cwd),
            None => cwd,
        };
        Project {
            key: repo.key.clone(),
            name: repo.name.clone(),
            top: top.to_path_buf(),
            root: PathBuf::from(&repo.root),
        }
    }

    fn alone(cwd: &Path) -> Project {
        Project {
            key: hub_platform::dir_key(cwd),
            name: probe::file_name(cwd),
            top: cwd.to_path_buf(),
            root: cwd.to_path_buf(),
        }
    }

    async fn known(cwd: &Path, known: Known) -> Result<Project, String> {
        let Some(repo) = known.repo else {
            return Ok(Project::alone(cwd));
        };
        let cwd = cwd.to_path_buf();
        let found = move || Project::in_repo(&cwd, &repo, known.subpath.as_deref());
        let found = tokio::task::spawn_blocking(found).await;
        found.map_err(|e| e.to_string())
    }
}

fn top_above<'a>(cwd: &'a Path, subpath: &str) -> Option<&'a Path> {
    let below: Vec<&str> = subpath.split('/').collect();
    let top = cwd.ancestors().nth(below.len())?;
    let is_cwd = |top: &Path, cwd: &Path| {
        let mut path = top.to_path_buf();
        path.extend(&below);
        hub_platform::dir_key(&path) == hub_platform::dir_key(cwd)
    };
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    (is_cwd(top, cwd) && is_cwd(&real(top)?, &real(cwd)?)).then_some(top)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Known {
    pub kind: FolderKind,
    pub repo: Option<RepoView>,
    pub subpath: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
}

impl Known {
    fn of(view: &FolderView) -> Known {
        Known {
            kind: view.kind,
            repo: view.repo.clone(),
            subpath: view.subpath.clone(),
            branch: view.branch.clone(),
            head: view.head.clone(),
        }
    }

    fn view(&self, key: &str) -> FolderView {
        FolderView {
            key: key.to_string(),
            kind: self.kind,
            repo: self.repo.clone(),
            subpath: self.subpath.clone(),
            branch: self.branch.clone(),
            head: self.head.clone(),
            git_error: None,
            missing: false,
        }
    }

    fn unknown() -> Known {
        Known {
            kind: FolderKind::Unknown,
            repo: None,
            subpath: None,
            branch: None,
            head: None,
        }
    }
}

#[derive(Debug, Clone)]
enum Watch {
    New,
    Repo {
        git_dir: PathBuf,
        head_file: Option<Vec<u8>>,
        dot_git: Vec<bool>,
        levels: usize,
        unused_git: Option<u32>,
    },
    Plain {
        dot_git: Vec<bool>,
    },
    Unreadable {
        rounds: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Follower {
    Session(String),
    Terminal(String),
}

struct Entry {
    cwd: PathBuf,
    followers: BTreeSet<Follower>,
    view: FolderView,
    saved: Option<Known>,
    watch: Watch,
    busy: bool,
    epoch: u64,
    checked: bool,
    place: Option<Place>,
}

impl Entry {
    fn has_session(&self) -> bool {
        let mut followers = self.followers.iter();
        followers.any(|follower| matches!(follower, Follower::Session(_)))
    }
}

#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    keys: HashMap<Follower, String>,
    loaded: HashMap<String, Known>,
    next_epoch: u64,
    listed: Vec<Listed>,
}

impl State {
    fn projects(&self) -> Vec<Listed> {
        let entries = self.entries.iter();
        let mut entries: Vec<_> = entries.filter(|(_, entry)| entry.has_session()).collect();
        entries.sort_by_key(|(key, entry)| (entry.view.kind != FolderKind::Main, *key));
        let mut found: Vec<Listed> = Vec::new();
        for project in entries.iter().filter_map(|(_, entry)| Listed::of(entry)) {
            if !found.iter().any(|there| there.key == project.key) {
                found.push(project);
            }
        }
        found.sort_by_cached_key(|project| (project.name.to_lowercase(), project.root.clone()));
        found
    }
}

enum Plan {
    Probe,
    Look(Watch),
}

enum Look {
    Missing,
    Same,
    Changed,
}

type Publish = Box<dyn Fn(&str, &FolderView) + Send + Sync>;

pub struct Folders {
    me: Weak<Folders>,
    db: Db,
    git: Option<PathBuf>,
    publish: Publish,
    on_terminals: OnceLock<Publish>,
    on_projects: OnceLock<Box<dyn Fn() + Send + Sync>>,
    log: Mutex<Option<Log>>,
    state: Mutex<State>,
    wake: Arc<Notify>,
    looked: watch::Sender<()>,
    poll: Mutex<Duration>,
    probes: Arc<Semaphore>,
    #[cfg(test)]
    pub(crate) probes_run: std::sync::atomic::AtomicUsize,
}

impl Folders {
    pub fn new(
        db: Db,
        git: Option<PathBuf>,
        publish: impl Fn(&str, &FolderView) + Send + Sync + 'static,
    ) -> Arc<Folders> {
        Arc::new_cyclic(|me| Folders {
            me: me.clone(),
            db,
            git,
            publish: Box::new(publish),
            on_terminals: OnceLock::new(),
            on_projects: OnceLock::new(),
            log: Mutex::new(None),
            state: Mutex::default(),
            wake: Arc::new(Notify::new()),
            looked: watch::Sender::new(()),
            poll: Mutex::new(POLL_EVERY),
            probes: Arc::new(Semaphore::new(PROBES_AT_ONCE)),
            #[cfg(test)]
            probes_run: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn on_terminals(&self, f: impl Fn(&str, &FolderView) + Send + Sync + 'static) {
        let _ = self.on_terminals.set(Box::new(f));
    }

    pub fn projects(&self) -> Vec<Listed> {
        self.lock().listed.clone()
    }

    pub fn on_projects(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_projects.set(Box::new(f));
    }

    fn list_projects_and_unlock(&self, mut state: MutexGuard<'_, State>) {
        let now = state.projects();
        if now == state.listed {
            return;
        }
        state.listed = now;
        drop(state);
        if let Some(tell) = self.on_projects.get() {
            tell();
        }
    }

    pub fn set_log(&self, log: Log) {
        *self.log.lock().unwrap_or_else(|p| p.into_inner()) = Some(log);
    }

    fn log_error(&self, message: &str) {
        if let Some(log) = &*self.log.lock().unwrap_or_else(|p| p.into_inner()) {
            log.error(message);
        }
    }

    pub fn set_poll(&self, every: Duration) {
        *self.poll.lock().unwrap_or_else(|p| p.into_inner()) = every;
    }

    fn poll(&self) -> Duration {
        *self.poll.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub async fn load(&self) {
        match self.db.call(|conn| db::load_all(conn)).await {
            Ok(rows) => {
                let mut state = self.lock();
                for (key, known) in rows {
                    if let Some(entry) = state.entries.get_mut(&key)
                        && entry.view.kind == FolderKind::Unknown
                    {
                        entry.view = known.view(&key);
                        entry.saved = Some(known.clone());
                    }
                    state.loaded.insert(key, known);
                }
                self.list_projects_and_unlock(state);
            }
            Err(e) => self.log_error(&format!("Couldn't read the folders: {e}")),
        }
    }

    pub async fn forget_unused(&self) {
        let unused: Vec<String> = {
            let mut state = self.lock();
            let State {
                entries, loaded, ..
            } = &mut *state;
            let unused = loaded
                .keys()
                .filter(|key| !entries.contains_key(*key))
                .cloned()
                .collect();
            loaded.retain(|key, _| entries.contains_key(key));
            unused
        };
        if unused.is_empty() {
            return;
        }
        let weak = self.weak_self();
        let forgotten = self
            .db
            .call(move |conn| {
                for key in &unused {
                    if weak
                        .upgrade()
                        .is_some_and(|f| f.lock().entries.contains_key(key))
                    {
                        continue;
                    }
                    db::delete(conn, key)?;
                }
                Ok(())
            })
            .await;
        if let Err(e) = forgotten {
            self.log_error(&format!("Couldn't forget the unused folders: {e}"));
        }
    }

    pub fn spawn(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let wake = self.wake.clone();
        tokio::spawn(async move {
            loop {
                let every = {
                    let Some(this) = weak.upgrade() else { return };
                    this.round();
                    this.poll()
                };
                tokio::select! {
                    _ = tokio::time::sleep(every) => {}
                    _ = wake.notified() => {}
                }
            }
        });
    }

    pub fn track(&self, follower: &Follower, cwd: &Path) {
        let key = hub_platform::dir_key(cwd);
        {
            let mut state = self.lock();
            if state.keys.get(follower) == Some(&key) {
                return;
            }
            if state.keys.contains_key(follower) {
                drop(state);
                self.untrack(follower);
                state = self.lock();
            }
            let loaded = state.loaded.get(&key).cloned();
            let epoch = state.next_epoch;
            if !state.entries.contains_key(&key) {
                state.next_epoch += 1;
            }
            let entry = state.entries.entry(key.clone()).or_insert_with(|| Entry {
                cwd: cwd.to_path_buf(),
                followers: BTreeSet::new(),
                view: loaded.clone().unwrap_or_else(Known::unknown).view(&key),
                saved: loaded,
                watch: Watch::New,
                busy: false,
                epoch,
                checked: false,
                place: None,
            });
            entry.followers.insert(follower.clone());
            if entry.checked {
                self.publish_to(follower, &entry.view);
            }
            state.keys.insert(follower.clone(), key);
            self.list_projects_and_unlock(state);
        }
        self.wake.notify_one();
    }

    pub fn untrack(&self, follower: &Follower) {
        let key = {
            let mut state = self.lock();
            let Some(key) = state.keys.remove(follower) else {
                return;
            };
            let Some(entry) = state.entries.get_mut(&key) else {
                return;
            };
            entry.followers.remove(follower);
            if !entry.followers.is_empty() {
                self.list_projects_and_unlock(state);
                return;
            }
            state.entries.remove(&key);
            self.looked.send_replace(());
            state.loaded.remove(&key);
            self.list_projects_and_unlock(state);
            key
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (db, weak) = (self.db.clone(), self.weak_self());
        runtime.spawn(async move {
            let still = weak.clone();
            let deleted = db
                .call(move |conn| {
                    if still
                        .upgrade()
                        .is_some_and(|f| f.lock().entries.contains_key(&key))
                    {
                        return Ok(());
                    }
                    db::delete(conn, &key)
                })
                .await;
            if let (Err(e), Some(this)) = (deleted, weak.upgrade()) {
                this.log_error(&format!("Couldn't forget a folder: {e}"));
            }
        });
    }

    pub fn get(&self, cwd: &Path) -> FolderView {
        let key = hub_platform::dir_key(cwd);
        let found = {
            let state = self.lock();
            state
                .entries
                .get(&key)
                .map(|entry| (entry.view.clone(), entry.checked))
                .ok_or_else(|| state.loaded.get(&key).cloned())
        };
        match found {
            Ok((view, true)) => view,
            Ok((mut view, false)) => {
                view.missing = !cwd.is_dir();
                view
            }
            Err(loaded) => FolderView {
                missing: !cwd.is_dir(),
                ..loaded.unwrap_or_else(Known::unknown).view(&key)
            },
        }
    }

    pub async fn project_of(&self, cwd: &Path) -> Result<Project, String> {
        let (known, is_followed) = {
            let state = self.lock();
            let key = hub_platform::dir_key(cwd);
            match state.entries.get(&key) {
                Some(entry) => (Some(Known::of(&entry.view)), true),
                None => (state.loaded.get(&key).cloned(), false),
            }
        };
        let known = known.filter(|known| known.kind != FolderKind::Unknown);
        if is_followed && let Some(known) = known {
            return Project::known(cwd, known).await;
        }
        let found = probe::probe(self.git.as_deref(), cwd).await;
        #[cfg(test)]
        self.probes_run
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match (found, known) {
            (Probe::Repo(p), _) => {
                let known = Known {
                    kind: p.kind,
                    repo: Some(p.repo),
                    subpath: p.subpath,
                    branch: p.branch,
                    head: p.head,
                };
                Project::known(cwd, known).await
            }
            (Probe::Plain { .. }, _) => Ok(Project::alone(cwd)),
            (Probe::Unreadable(_), Some(known)) => Project::known(cwd, known).await,
            (Probe::Unreadable(_), None) if self.git.is_none() => Ok(Project::alone(cwd)),
            (Probe::Unreadable(why), None) => Err(why),
        }
    }

    fn weak_self(&self) -> Weak<Folders> {
        self.me.clone()
    }

    fn round(self: &Arc<Self>) {
        let jobs: Vec<(String, u64, PathBuf, Plan)> = {
            let mut state = self.lock();
            state
                .entries
                .iter_mut()
                .filter(|(_, entry)| !entry.busy)
                .map(|(key, entry)| {
                    let plan = match &mut entry.watch {
                        Watch::New => Plan::Probe,
                        Watch::Unreadable { rounds } => {
                            *rounds += 1;
                            if *rounds >= UNREADABLE_ROUNDS {
                                Plan::Probe
                            } else {
                                Plan::Look(entry.watch.clone())
                            }
                        }
                        Watch::Repo {
                            unused_git: Some(rounds),
                            ..
                        } => {
                            *rounds += 1;
                            if *rounds <= UNUSED_GIT_ROUNDS || *rounds % UNREADABLE_ROUNDS == 0 {
                                Plan::Probe
                            } else {
                                Plan::Look(entry.watch.clone())
                            }
                        }
                        other => Plan::Look(other.clone()),
                    };
                    entry.busy = true;
                    (key.clone(), entry.epoch, entry.cwd.clone(), plan)
                })
                .collect()
        };
        for (key, epoch, cwd, plan) in jobs {
            let weak = Arc::downgrade(self);
            tokio::spawn(job(weak, key, epoch, cwd, plan));
        }
    }

    fn entry_of<'a>(state: &'a mut State, key: &str, epoch: u64) -> Option<&'a mut Entry> {
        state.entries.get_mut(key).filter(|e| e.epoch == epoch)
    }

    fn done(&self, key: &str, epoch: u64) {
        if let Some(entry) = Self::entry_of(&mut self.lock(), key, epoch) {
            entry.busy = false;
        }
    }

    fn set_missing(&self, key: &str, epoch: u64) {
        let mut state = self.lock();
        let Some(entry) = Self::entry_of(&mut state, key, epoch) else {
            return;
        };
        entry.checked = true;
        self.looked.send_replace(());
        entry.watch = Watch::New;
        if !entry.view.missing {
            entry.view.missing = true;
            self.tell(entry);
        }
        entry.busy = false;
    }

    async fn take(self: &Arc<Self>, key: &str, epoch: u64, found: Probe) {
        let (changed, save) = {
            let mut state = self.lock();
            let Some(entry) = Self::entry_of(&mut state, key, epoch) else {
                return;
            };
            entry.checked = true;
            self.looked.send_replace(());
            let mut view = entry.view.clone();
            view.missing = false;
            match found {
                Probe::Repo(p) => {
                    entry.place = Some(Place::of(&p));
                    view.kind = p.kind;
                    view.repo = Some(p.repo);
                    view.branch = p.branch;
                    view.head = p.head;
                    view.git_error = None;
                    let levels = p.subpath.as_deref().map_or(0, |s| s.split('/').count());
                    // git passed over a `.git` here, most likely because `git init` had
                    // not finished writing it.
                    let unused = p.dot_git.iter().take(levels).any(|&has| has);
                    let unused_git = match (&entry.watch, unused) {
                        (_, false) => None,
                        (Watch::Repo { unused_git, .. }, true) => Some(unused_git.unwrap_or(0)),
                        (_, true) => Some(0),
                    };
                    entry.watch = Watch::Repo {
                        git_dir: p.git_dir,
                        head_file: p.head_file,
                        dot_git: p.dot_git,
                        levels,
                        unused_git,
                    };
                    view.subpath = p.subpath;
                }
                Probe::Plain { dot_git } => {
                    view.kind = FolderKind::Plain;
                    view.repo = None;
                    view.subpath = None;
                    view.branch = None;
                    view.head = None;
                    view.git_error = None;
                    entry.place = None;
                    entry.watch = Watch::Plain { dot_git };
                }
                Probe::Unreadable(why) => {
                    view.git_error = Some(why);
                    entry.watch = Watch::Unreadable { rounds: 0 };
                }
            }
            let known = Known::of(&view);
            let save = (view.kind != FolderKind::Unknown && entry.saved.as_ref() != Some(&known))
                .then(|| {
                    entry.saved = Some(known.clone());
                    known
                });
            let changed = view != entry.view;
            entry.view = view;
            self.list_projects_and_unlock(state);
            (changed, save)
        };
        if let Some(known) = save {
            let (weak, key) = (Arc::downgrade(self), key.to_string());
            let saved = self
                .db
                .call(move |conn| {
                    if weak
                        .upgrade()
                        .is_some_and(|f| f.lock().entries.contains_key(&key))
                    {
                        db::save(conn, &key, &known)
                    } else {
                        Ok(())
                    }
                })
                .await;
            if let Err(e) = saved {
                self.log_error(&format!("Couldn't keep a folder: {e}"));
            }
        }
        let mut state = self.lock();
        let Some(entry) = Self::entry_of(&mut state, key, epoch) else {
            return;
        };
        if changed {
            self.tell(entry);
        }
        entry.busy = false;
    }

    fn tell(&self, entry: &Entry) {
        for follower in &entry.followers {
            self.publish_to(follower, &entry.view);
        }
    }

    fn publish_to(&self, follower: &Follower, view: &FolderView) {
        match follower {
            Follower::Session(id) => (self.publish)(id, view),
            Follower::Terminal(id) => {
                if let Some(publish) = self.on_terminals.get() {
                    publish(id, view);
                }
            }
        }
    }
}

async fn job(weak: Weak<Folders>, key: String, epoch: u64, cwd: PathBuf, plan: Plan) {
    let at = cwd.clone();
    let look = tokio::task::spawn_blocking(move || look(&at, &plan)).await;
    let Some(this) = weak.upgrade() else { return };
    let (gone, ask) = match look {
        Ok(Look::Missing) => (true, false),
        Ok(Look::Same) => (false, false),
        Ok(Look::Changed) => (false, true),
        Err(_) => (false, false),
    };
    if gone {
        this.set_missing(&key, epoch);
        return;
    }
    if !ask {
        this.done(&key, epoch);
        return;
    }
    let (git, probes) = (this.git.clone(), this.probes.clone());
    drop(this);
    let Ok(_permit) = probes.acquire_owned().await else {
        return;
    };
    let found = probe::probe(git.as_deref(), &cwd).await;
    let Some(this) = weak.upgrade() else { return };
    #[cfg(test)]
    this.probes_run
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    this.take(&key, epoch, found).await;
}

fn look(cwd: &Path, plan: &Plan) -> Look {
    if !cwd.is_dir() {
        return Look::Missing;
    }
    let watch = match plan {
        Plan::Probe => return Look::Changed,
        Plan::Look(watch) => watch,
    };
    let changed = match watch {
        Watch::New => true,
        Watch::Unreadable { .. } => false,
        Watch::Plain { dot_git } => dot_git_above(cwd) != *dot_git,
        Watch::Repo {
            git_dir,
            head_file,
            dot_git,
            levels,
            unused_git: _,
        } => {
            read_head(git_dir) != *head_file || {
                let now = dot_git_above(cwd);
                now.get(..*levels) != dot_git.get(..*levels)
            }
        }
    };
    if changed { Look::Changed } else { Look::Same }
}

#[cfg(test)]
mod tests;
