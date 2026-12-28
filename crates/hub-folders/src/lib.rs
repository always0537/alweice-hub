//! What git says about each session's working folder: which repo, the main checkout or a
//! worktree, the folder under its root, the branch (or the commit when detached).
//!
//! [`Folders`] follows the working folders of the sessions in the list (DESIGN-10 I7). A
//! background task looks at each one every 2 seconds without running git (is it a folder, what
//! its `HEAD` file holds, whether a `.git` appeared above it) and asks git again only when
//! something changed. What it learns goes out as `session.patch {"folder": …}` to each session
//! in that folder, and the part worth keeping across restarts goes in the `folders` table.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{Notify, Semaphore};

use hub_base::Db;
use hub_base::log::Log;
use hub_base::paths::PathRule;
use hub_base::store::Migration;

mod db;
pub mod probe;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use probe::{Probe, dot_git_above, read_head};

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 7,
    sql: include_str!("../migrations/0007_folders.sql"),
}];

/// The rules of this part's paths: it serves none.
pub fn rules() -> Vec<PathRule> {
    Vec::new()
}

/// How often the folders are looked at.
pub const POLL_EVERY: Duration = Duration::from_secs(2);

/// After git could not be read, how many rounds pass before it is asked again.
const UNREADABLE_ROUNDS: u32 = 15;

/// How many git probes may run at once.
const PROBES_AT_ONCE: usize = 4;

/// While a usable-looking `.git` sits inside a folder's work tree and git did not use it, git
/// is asked again every round for this many rounds (one caught half made by `git init`
/// becomes a repo of its own a moment later), then every [`UNREADABLE_ROUNDS`] (a broken one
/// may never).
const UNUSED_GIT_ROUNDS: u32 = 5;

/// A working folder as the sessions show it. JSON:
/// `{"key":"d:\\work\\wt","kind":"worktree","repo":{"key":"d:\\work\\repo\\.git","name":"repo",
/// "root":"D:\\work\\repo"},"subpath":null,"branch":"feat","head":null,"gitError":null,
/// "missing":false}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    /// `dir_key` of the working folder.
    pub key: String,
    /// The last kind known.
    pub kind: FolderKind,
    /// The repo, for `main` and `worktree`.
    pub repo: Option<RepoView>,
    /// Where the folder is under its work tree's root, `/`-separated (`web`); `None` at the root.
    pub subpath: Option<String>,
    /// The current branch's short name; `None` when detached.
    pub branch: Option<String>,
    /// The commit when detached (7 characters or more); `None` otherwise.
    pub head: Option<String>,
    /// Why git could not be read the last time it was asked; `kind`, `repo`, `subpath`,
    /// `branch` and `head` are then the last known.
    pub git_error: Option<String>,
    /// The folder is not a folder now.
    pub missing: bool,
}

/// What a working folder is. JSON: `"main"`, `"worktree"`, `"plain"`, `"unknown"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    /// A repo's main checkout (or a folder under it).
    Main,
    /// A linked worktree (or a folder under it).
    Worktree,
    /// Not in any repo.
    Plain,
    /// Never told apart: not looked at yet, or git could not be read from the start.
    Unknown,
}

/// The repo a working folder belongs to. JSON: `{"key":"…","name":"repo","root":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoView {
    /// `dir_key` of the repo's common git folder: the same for its main checkout and its
    /// worktrees, different for each submodule.
    pub key: String,
    /// The folder name of the main checkout (a bare repo's without `.git`).
    pub name: String,
    /// The main checkout (a bare repo's own folder), normalized.
    pub root: String,
}

/// The project a working folder belongs to: a repo with all its worktrees, or, outside any repo,
/// the folder itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// The same for every folder of the project.
    pub key: String,
    pub name: String,
    /// The root of the work tree the folder is in, spelled as the folder is; the folder itself
    /// when it was reached through a link into the work tree. agy then reads only the files of
    /// that folder and looks at none above it.
    pub top: PathBuf,
    /// The same for every folder of the project: a repo's main checkout (a bare repo's own
    /// folder), or the folder itself.
    pub root: PathBuf,
}

/// A project that has sessions in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// As in [`Project`], like `name` and `root`.
    pub key: String,
    pub name: String,
    pub root: PathBuf,
    pub is_repo: bool,
}

impl Listed {
    /// `None` while nobody knows which project the folder belongs to.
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
    /// Blocks when there is a `subpath`: links are looked up on the disk.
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

/// The folder above `cwd` that has it at `subpath`; `None` when a link leads there, also one
/// called like the folder it leads to.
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

/// The part of a [`FolderView`] kept in the `folders` table: the last known kind, repo and
/// branch. Why git could not be read and whether the folder is missing are looked at again
/// after each start.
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

/// What the last probe left to compare against, and when to ask git again.
#[derive(Debug, Clone)]
enum Watch {
    /// Not asked this run (or the folder came back): ask now.
    New,
    Repo {
        git_dir: PathBuf,
        head_file: Option<Vec<u8>>,
        dot_git: Vec<bool>,
        /// How many folders from the folder itself lie below the work tree's root.
        levels: usize,
        /// Rounds since git last passed over a `.git` below the work tree's root (see
        /// [`UNUSED_GIT_ROUNDS`]); `None` while git's answer and the `.git`s agree.
        unused_git: Option<u32>,
    },
    Plain {
        dot_git: Vec<bool>,
    },
    /// git could not be read; rounds since.
    Unreadable {
        rounds: u32,
    },
}

/// A folder followed.
struct Entry {
    cwd: PathBuf,
    sessions: BTreeSet<String>,
    /// What the sessions were last told (or the start value).
    view: FolderView,
    /// What the `folders` table holds for it.
    saved: Option<Known>,
    watch: Watch,
    /// A job (look, probe, table write, patch) of it is in progress. Held until its patch is
    /// sent, so one folder's patches go out in the order its probes ended.
    busy: bool,
    /// Tells this entry from one made for the same folder after it was dropped, so a job of
    /// the old one does not touch the new one.
    epoch: u64,
    /// Whether `view.missing` was looked at yet.
    checked: bool,
}

#[derive(Default)]
struct State {
    /// By `dir_key` of the folder.
    entries: HashMap<String, Entry>,
    /// Session id → key of its folder.
    ids: HashMap<String, String>,
    /// What the table held at the start, by key.
    loaded: HashMap<String, Known>,
    /// The `epoch` of the next entry made.
    next_epoch: u64,
    /// The projects of `entries`, as [`Folders::projects`] gives them.
    listed: Vec<Listed>,
}

impl State {
    fn projects(&self) -> Vec<Listed> {
        let mut entries: Vec<(&String, &Entry)> = self.entries.iter().collect();
        // The spelling of a repo's root comes from its main checkout when there is a session.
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

/// What one round decided to do with a folder.
enum Plan {
    /// Ask git if it is a folder.
    Probe,
    /// Look without git.
    Look(Watch),
}

/// What looking at a folder without git found.
enum Look {
    Missing,
    Same,
    Changed,
}

type Publish = Box<dyn Fn(&str, &FolderView) + Send + Sync>;

/// The working folders of the sessions in the list (see the module docs).
pub struct Folders {
    /// The `Arc` these folders live in, for work that outlives a call.
    me: Weak<Folders>,
    db: Db,
    git: Option<PathBuf>,
    publish: Publish,
    /// Told that [`Folders::projects`] has changed.
    on_projects: OnceLock<Box<dyn Fn() + Send + Sync>>,
    log: Mutex<Option<Log>>,
    state: Mutex<State>,
    wake: Arc<Notify>,
    poll: Mutex<Duration>,
    probes: Arc<Semaphore>,
    /// How many times git was asked about a folder.
    #[cfg(test)]
    pub(crate) probes_run: std::sync::atomic::AtomicUsize,
}

impl Folders {
    /// The folders, following none yet; `publish` sends a session its folder. The `folders`
    /// table is read by [`Folders::load`].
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
            on_projects: OnceLock::new(),
            log: Mutex::new(None),
            state: Mutex::default(),
            wake: Arc::new(Notify::new()),
            poll: Mutex::new(POLL_EVERY),
            probes: Arc::new(Semaphore::new(PROBES_AT_ONCE)),
            #[cfg(test)]
            probes_run: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The projects the sessions in the list belong to, by name. Runs no git: a folder nobody has
    /// looked at yet is left out until it is.
    pub fn projects(&self) -> Vec<Listed> {
        self.lock().listed.clone()
    }

    /// Has `f` called at every change of [`Folders::projects`] from now on. It is called with the
    /// folders locked, so that whoever sees the change can rely on its having been called: it must
    /// not block, nor ask the folders anything. Only the first one set counts.
    pub fn on_projects(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_projects.set(Box::new(f));
    }

    /// Call it after every change of the entries, before the state is let go.
    fn list_projects(&self, state: &mut State) {
        let now = state.projects();
        if now != state.listed {
            state.listed = now;
            if let Some(tell) = self.on_projects.get() {
                tell();
            }
        }
    }

    /// Where database failures are written.
    pub fn set_log(&self, log: Log) {
        *self.log.lock().unwrap_or_else(|p| p.into_inner()) = Some(log);
    }

    fn log_error(&self, message: &str) {
        if let Some(log) = &*self.log.lock().unwrap_or_else(|p| p.into_inner()) {
            log.error(message);
        }
    }

    /// How often the folders are looked at ([`POLL_EVERY`] unless set); before [`Folders::spawn`].
    pub fn set_poll(&self, every: Duration) {
        *self.poll.lock().unwrap_or_else(|p| p.into_inner()) = every;
    }

    fn poll(&self) -> Duration {
        *self.poll.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Reads the last known of every folder from the `folders` table; folders followed from
    /// then on start from it. A failure is logged, and they start unknown.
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
                self.list_projects(&mut state);
            }
            Err(e) => self.log_error(&format!("Couldn't read the folders: {e}")),
        }
    }

    /// Drops what the `folders` table holds of folders no session is followed in: rows left
    /// when the core stopped before a row of the last session's folder went, or that delete
    /// failed. Call it once every session in the list is followed. A failure is logged.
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
                    // Followed again meanwhile: its row stays.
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

    /// Starts looking at the folders in the background. The task holds the folders weakly: it
    /// ends once they are dropped.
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

    /// Follows the folder of a session put in the list (or found there at the start). A new
    /// folder is looked at in the next round, which starts now; git is not run here. A session
    /// joining a folder looked at already is sent its folder at once. Following the same
    /// session in the same folder again changes nothing.
    pub fn track(&self, session_id: &str, cwd: &Path) {
        let key = hub_platform::dir_key(cwd);
        {
            let mut state = self.lock();
            if state.ids.get(session_id) == Some(&key) {
                return;
            }
            if state.ids.contains_key(session_id) {
                drop(state);
                self.untrack(session_id);
                state = self.lock();
            }
            let loaded = state.loaded.get(&key).cloned();
            let epoch = state.next_epoch;
            if !state.entries.contains_key(&key) {
                state.next_epoch += 1;
            }
            let entry = state.entries.entry(key.clone()).or_insert_with(|| Entry {
                cwd: cwd.to_path_buf(),
                sessions: BTreeSet::new(),
                view: loaded.clone().unwrap_or_else(Known::unknown).view(&key),
                saved: loaded,
                watch: Watch::New,
                busy: false,
                epoch,
                checked: false,
            });
            entry.sessions.insert(session_id.to_string());
            // A folder looked at already may have changed after the session's view was made,
            // and its next `session.patch` only comes with its next change: tell it now. Under
            // the lock, so a newer view taken in later is told after this one.
            if entry.checked {
                (self.publish)(session_id, &entry.view);
            }
            state.ids.insert(session_id.to_string(), key);
            self.list_projects(&mut state);
        }
        self.wake.notify_one();
    }

    /// Stops following a session taken off the list. When its folder has no other session,
    /// the folder is no longer looked at and its row in the `folders` table goes.
    pub fn untrack(&self, session_id: &str) {
        let key = {
            let mut state = self.lock();
            let Some(key) = state.ids.remove(session_id) else {
                return;
            };
            let Some(entry) = state.entries.get_mut(&key) else {
                return;
            };
            entry.sessions.remove(session_id);
            if !entry.sessions.is_empty() {
                return;
            }
            state.entries.remove(&key);
            state.loaded.remove(&key);
            self.list_projects(&mut state);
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
                    // Followed again meanwhile: the row stays.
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

    /// The folder `cwd` as the sessions see it. One not followed is what the `folders` table
    /// held at the start (what [`Folders::track`] would start it from), else `unknown`. Whether
    /// it is missing is looked at now when no round has looked yet: run it off the async
    /// threads.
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

    /// The project `cwd` belongs to. Git is only asked about a folder not followed or not known
    /// yet; when it cannot be read, what was known last counts, and `Err` is why nothing is
    /// known. Poll it on a Tokio worker: it runs git.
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

    /// A weak handle to these folders, for the work that outlives a call.
    fn weak_self(&self) -> Weak<Folders> {
        self.me.clone()
    }

    /// One round: each folder not being looked at gets a job of its own.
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

    /// The entry of a job's folder, unless it was dropped (or made again) since the job began.
    fn entry_of<'a>(state: &'a mut State, key: &str, epoch: u64) -> Option<&'a mut Entry> {
        state.entries.get_mut(key).filter(|e| e.epoch == epoch)
    }

    /// Ends a job: the folder may be looked at again.
    fn done(&self, key: &str, epoch: u64) {
        if let Some(entry) = Self::entry_of(&mut self.lock(), key, epoch) {
            entry.busy = false;
        }
    }

    /// Ends a job that found the folder is not a folder now: told, then free again.
    fn set_missing(&self, key: &str, epoch: u64) {
        let mut state = self.lock();
        let Some(entry) = Self::entry_of(&mut state, key, epoch) else {
            return;
        };
        entry.checked = true;
        entry.watch = Watch::New;
        if !entry.view.missing {
            entry.view.missing = true;
            self.tell(entry);
        }
        entry.busy = false;
    }

    /// Ends a job that asked git: the new view, the table, then the sessions told. The folder
    /// stays busy until they are, so its next job cannot tell them anything before this one.
    async fn take(self: &Arc<Self>, key: &str, epoch: u64, found: Probe) {
        let (changed, save) = {
            let mut state = self.lock();
            let Some(entry) = Self::entry_of(&mut state, key, epoch) else {
                return;
            };
            entry.checked = true;
            let mut view = entry.view.clone();
            view.missing = false;
            match found {
                Probe::Repo(p) => {
                    view.kind = p.kind;
                    view.repo = Some(p.repo);
                    view.branch = p.branch;
                    view.head = p.head;
                    view.git_error = None;
                    let levels = p.subpath.as_deref().map_or(0, |s| s.split('/').count());
                    // A `.git` between the folder and the root git named: git passed over it,
                    // most likely because `git init` had not finished writing it. Keep asking
                    // (see `round`) instead of taking it as seen.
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
            self.list_projects(&mut state);
            (changed, save)
        };
        if let Some(known) = save {
            let (weak, key) = (Arc::downgrade(self), key.to_string());
            let saved = self
                .db
                .call(move |conn| {
                    // Not followed any more: its row is gone or going.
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
        // The sessions in the folder now: one taken off the list meanwhile is not told.
        let mut state = self.lock();
        let Some(entry) = Self::entry_of(&mut state, key, epoch) else {
            return;
        };
        if changed {
            self.tell(entry);
        }
        entry.busy = false;
    }

    /// Sends the entry's view to each of its sessions. Called under the state lock, so what one
    /// folder sends goes out in the order it was decided.
    fn tell(&self, entry: &Entry) {
        for id in &entry.sessions {
            (self.publish)(id, &entry.view);
        }
    }
}

/// Looks at one folder, asks git when that is called for, and takes in the result.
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

/// Looks at a folder without git: missing, the same, or changed (or due) so git is asked.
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
