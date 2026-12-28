//! Bringing the files of the projects to what is set for them (ADR-64-1): every project that has
//! sessions here says in each kind of agent's own file there which of the Hub's plugins are on, so
//! that an agent started outside the Hub has them too. A setting that was changed in the files is put
//! back; a copy of a plugin is only looked at for which packing it is. What is not the Hub's in the
//! files is never read for that, nor changed.
//!
//! It is looked at when the core starts, once a minute, when the list of projects changes, after
//! every job, and when an agent is added or removed. A project that leaves the list is left as it
//! is; only a plugin or a kind of agent that goes is taken out of that one too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use hub_agent_base::plugins::{NotWritten, Plan, ProjectAt, ProjectProblem, Written};
use hub_agent_base::quota::mask;
use hub_agent_base::registry::{self, Record};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_folders::probe::GIT_NOT_FOUND;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use tokio::sync::{Notify, OwnedMutexGuard};

use super::agents::{Places, ctx};
use super::list::in_store;
use super::package;
use super::project_git::{Exclude, Repo, line_of};
use super::project_place::{AccountFolders, Place, shared};
use super::projects::{self, ProjectPlugins, Switches, blocking};
use super::removals;
use super::service::{Driver, Inner};

/// A project in `GET /api/plugins/hub`.
#[derive(Debug, Serialize)]
pub(crate) struct ProjectView {
    key: String,
    name: String,
    root: String,
    /// By kind of agent, each plugin with whether it is on.
    set: BTreeMap<String, Switches>,
    /// By kind of agent, why its files there are not as is set.
    problems: BTreeMap<String, Codes>,
}

/// What the API calls the problems.
pub(crate) type Codes = Vec<&'static str>;

/// By the project's key and the kind of agent; none is empty.
type Problems = BTreeMap<String, BTreeMap<String, Codes>>;

/// What the syncing and the requests share.
#[derive(Default)]
pub(super) struct Syncing {
    wake: Arc<Notify>,
    /// Held by whoever writes to a project, in the blocking threads that do it too: one at a time,
    /// and the core does not stop in between.
    writing: Arc<tokio::sync::Mutex<()>>,
    problems: Mutex<Problems>,
}

impl Syncing {
    /// Has every project looked at. Does not wait for it.
    pub fn wake(&self) {
        // Kept for later while it looks.
        self.wake.notify_one();
    }

    /// Returns once nobody writes to a project.
    pub async fn finished(&self) {
        drop(self.writing.lock().await);
    }

    fn problems(&self) -> MutexGuard<'_, Problems> {
        self.problems.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Drops those of the problems `known` that are not looked at any more.
    fn forget(&self, known: &Problems, is_looked_at: impl Fn(&str, &str) -> bool) {
        for (project, kinds) in known {
            for kind in kinds.keys().filter(|kind| !is_looked_at(project, kind)) {
                self.keep(project, kind, &Codes::new());
            }
        }
    }

    /// Whether the files of `kind` in a project could not be written the last time, for a reason
    /// that is in the log.
    fn has_failed(&self, project: &str, kind: &str) -> bool {
        let problems = self.problems();
        let codes = problems.get(project).and_then(|kinds| kinds.get(kind));
        codes.is_some_and(|codes| codes.contains(&ProjectProblem::failed("").code()))
    }

    /// Keeps the problems of `kind` in a project; what they were.
    fn keep(&self, project: &str, kind: &str, now: &Codes) -> Codes {
        let mut problems = self.problems();
        let of_project = problems.entry(project.to_string()).or_default();
        let old = match now.is_empty() {
            true => of_project.remove(kind),
            false => of_project.insert(kind.to_string(), now.clone()),
        };
        if of_project.is_empty() {
            problems.remove(project);
        }
        old.unwrap_or_default()
    }
}

/// What the Hub left in a project for one kind of agent.
struct Row {
    kind: String,
    project: String,
    root: PathBuf,
    written: Written,
}

const SELECT: &str = "SELECT kind, project_key, root, written FROM project_files";

fn read(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let written: String = r.get(3)?;
    Ok(Row {
        kind: r.get(0)?,
        project: r.get(1)?,
        root: PathBuf::from(r.get::<_, String>(2)?),
        written: serde_json::from_str(&written).unwrap_or_default(),
    })
}

fn all(c: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut rows = c.prepare(&format!("{SELECT} ORDER BY kind, project_key"))?;
    rows.query_map([], read)?.collect()
}

fn find(c: &Connection, kind: &str, project: &str) -> rusqlite::Result<Option<Row>> {
    let sql = format!("{SELECT} WHERE kind = ?1 AND project_key = ?2");
    c.query_row(&sql, [kind, project], read).optional()
}

/// Leaves no row for nothing.
fn save(c: &Connection, kind: &str, place: &Place, written: &Written) -> rusqlite::Result<()> {
    if written.is_empty() {
        return delete(c, kind, place.key());
    }
    let written = serde_json::to_string(written)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    c.execute(
        "INSERT INTO project_files (kind, project_key, root, written) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (kind, project_key)
         DO UPDATE SET root = excluded.root, written = excluded.written",
        params![kind, place.key(), place.root().to_string_lossy(), written],
    )?;
    Ok(())
}

fn delete(c: &Connection, kind: &str, project: &str) -> rusqlite::Result<()> {
    let sql = "DELETE FROM project_files WHERE kind = ?1 AND project_key = ?2";
    c.execute(sql, [kind, project])?;
    Ok(())
}

/// The plugins the Hub itself turns off in the project's files, for `kind`.
pub(super) fn excluded(c: &Connection, kind: &str, project: &str) -> rusqlite::Result<Vec<String>> {
    let row = find(c, kind, project)?;
    Ok(row
        .map(|row| row.written.excluded.into_iter().collect())
        .unwrap_or_default())
}

/// Forgets what is set in the agents of `kind`, unless one is there.
fn forget_kind(c: &Connection, kind: &str) -> rusqlite::Result<()> {
    let sql = "DELETE FROM project_switches
               WHERE kind = ?1 AND NOT EXISTS (SELECT 1 FROM agents WHERE kind = ?1)";
    c.execute(sql, [kind])?;
    Ok(())
}

/// Which of the projects `keys`, which are one folder, has its files say what is set for it in the
/// agents of `kind`: one that did so before, else one with a setting. Two at once would undo each
/// other's.
fn writer<'k>(
    c: &Connection,
    kind: &str,
    keys: &'k [String],
) -> rusqlite::Result<Option<&'k String>> {
    for key in keys {
        if find(c, kind, key)?.is_some() {
            return Ok(Some(key));
        }
    }
    let set = projects::of_kind(c, kind)?;
    Ok(keys.iter().find(|key| set.contains_key(*key)))
}

/// One kind of agent in one project, with all that writing there needs.
#[derive(Clone)]
struct Subject {
    inner: Arc<Inner>,
    env: AgentEnv,
    kind: &'static dyn AgentKind,
    driver: Driver,
    /// The registered agents, of every kind.
    records: Arc<Vec<Record>>,
    place: Place,
    /// The keys of the listed projects that are this folder, when there are more than this one.
    shared: Vec<String>,
}

/// What would come of turning the Hub's plugins on in a project.
#[derive(Default)]
pub(super) struct Tried {
    /// Of the files asked about, those Git tracks.
    pub tracked: BTreeSet<String>,
    /// Why its files could not say so, by plugin.
    pub problems: BTreeMap<String, ProjectProblem>,
}

/// What is set in a project, and what the table says the Hub left there.
struct Known {
    switches: Switches,
    row: Option<Row>,
    /// Whether another project is the same folder, and writes to it.
    is_others: bool,
}

/// Why nothing is written for a project whose folder is another one's.
fn is_written_by_another() -> ProjectProblem {
    let why = "another project in the list is the same folder, and what is set there counts";
    ProjectProblem::failed(why)
}

/// What became of a project's files.
#[derive(Default)]
pub(super) struct Brought {
    /// Why they are not all as is set.
    pub problem: Option<ProjectProblem>,
    /// What they were to say.
    pub switches: Switches,
    codes: Codes,
    /// Whether what is wrong is not what was the last time.
    is_new: bool,
}

/// The turn of whoever writes to a project. A clone goes along with whatever blocks.
pub(super) type Turn = Arc<OwnedMutexGuard<()>>;

/// What a look at a project found.
struct Look {
    switches: Switches,
    before: Written,
    /// Whether `before` is what the table says of this very folder.
    is_known: bool,
    plan: Result<Plan, ProjectProblem>,
    /// Whether an account ignores the files.
    is_untrusted: bool,
    /// Whether another project is the same folder, and writes to it.
    is_others: bool,
}

impl Subject {
    /// Blocks.
    fn at<T>(&self, tracked: &BTreeSet<String>, f: impl FnOnce(ProjectAt<'_>) -> T) -> T {
        let places = Places::of(&self.inner);
        let own = self.records.iter();
        let own = own.filter(|record| record.kind == self.kind.kind());
        let accounts: Vec<_> = own.map(|record| ctx(&self.env, record)).collect();
        f(ProjectAt {
            root: self.place.root(),
            hub: places.hub(&self.inner),
            folders: &self.inner.switch_folders().root,
            accounts: &accounts,
            tracked,
        })
    }

    /// Called with the shelf held.
    fn known(&self) -> Result<Known, String> {
        let installed = package::installed(&self.inner.store());
        let (kind, key) = (self.kind.kind(), self.place.key());
        self.inner.settings.db.call_blocking(|c| {
            let tx = c.transaction()?;
            let set = projects::of_kind(&tx, kind)?
                .remove(key)
                .unwrap_or_default();
            let mut switches = Switches::new();
            for (name, on) in set {
                // One that is being removed is as good as gone.
                if let Some(there) = in_store(&installed, &name)
                    && !removals::is_marked(&tx, &name)?
                {
                    switches.insert(there.marker.plugin.clone(), on);
                }
            }
            let writer = writer(&tx, kind, &self.shared)?;
            Ok(Known {
                switches,
                row: find(&tx, kind, key)?,
                is_others: writer.is_some_and(|writer| writer != key),
            })
        })
    }

    /// What it takes for the files to say `switches`.
    fn plan(&self, switches: &Switches, before: &Written) -> Result<Plan, ProjectProblem> {
        self.place.check()?;
        self.at(&BTreeSet::new(), |at| {
            self.driver.get().plan_project(at, switches, before)
        })
    }

    /// What is to be on and off there, and what that takes. Called with the shelf held.
    fn look(&self) -> Result<Look, String> {
        let Known {
            switches,
            row,
            is_others,
        } = self.known()?;
        let is_known = row.as_ref().is_none_or(|row| row.root == self.place.root());
        let before = row.map(|row| row.written).unwrap_or_default();
        let driver = self.driver.get();
        let plan = self.plan(&switches, &before);
        let is_untrusted = !switches.is_empty()
            && self.at(&BTreeSet::new(), |at| {
                let mut accounts = at.accounts.iter();
                accounts.any(|account| driver.is_untrusted(*account, at.root))
            });
        Ok(Look {
            switches,
            before,
            is_known,
            plan,
            is_untrusted,
            is_others,
        })
    }

    /// The paths that would change if each of `plugins`, by itself, were on there too, or why it
    /// cannot be. Called with the shelf held.
    fn try_on(
        &self,
        plugins: BTreeSet<String>,
    ) -> Result<BTreeMap<String, Result<BTreeSet<String>, ProjectProblem>>, String> {
        let Known {
            switches,
            row,
            is_others,
        } = self.known()?;
        if is_others {
            let all = plugins.into_iter();
            return Ok(all
                .map(|name| (name, Err(is_written_by_another())))
                .collect());
        }
        let before = row.map(|row| row.written).unwrap_or_default();
        let accounts = AccountFolders::of(&self.env, &self.records, &self.inner.settings.kinds);
        let tried = plugins.into_iter().map(|name| {
            let mut switches = switches.clone();
            switches.insert(name.clone(), true);
            let paths = self.plan(&switches, &before).and_then(|plan| {
                self.place.check_paths(&plan.paths, &accounts)?;
                plan.problem.map_or(Ok(plan.paths), Err)
            });
            (name, paths)
        });
        Ok(tried.collect())
    }

    /// `None` for a folder outside Git.
    fn repo(&self) -> Result<Option<Repo<'_>>, ProjectProblem> {
        if !self.place.is_repo() {
            return Ok(None);
        }
        let git = self.inner.settings.git.as_deref();
        Ok(Some(Repo {
            git: git.ok_or_else(|| ProjectProblem::failed(GIT_NOT_FOUND))?,
            root: self.place.root(),
        }))
    }

    async fn save(&self, written: Written) -> Result<(), String> {
        let (kind, place) = (self.kind.kind(), self.place.clone());
        let db = &self.inner.settings.db;
        db.call(move |c| save(c, kind, &place, &written)).await
    }

    /// Leaves the project's files as is set. Why they are not, whether an account ignores them, and
    /// what is set.
    async fn bring(&self, turn: &Turn) -> Result<(Option<ProjectProblem>, bool, Switches), String> {
        let shelf = self.inner.read_shelf().await;
        let (subject, held) = (self.clone(), turn.clone());
        let look = blocking(move || {
            let _held = (shelf, held);
            subject.look()
        });
        let look = look.await??;
        if look.is_others {
            let problem = (!look.switches.is_empty()).then(is_written_by_another);
            return Ok((problem, false, look.switches));
        }
        // Nothing is set, and nothing of the Hub's is known to be there: whatever is odd about the
        // project is none of the Hub's business.
        let is_idle = look.switches.is_empty() && look.before.is_empty();
        let is_untrusted = look.is_untrusted;
        let switches = look.switches.clone();
        let problem = match look.plan.clone() {
            Ok(plan) => self.carry_out(turn, look, plan).await?,
            Err(problem) => Some(problem),
        };
        Ok(match problem.filter(|_| !is_idle) {
            Some(ProjectProblem::Missing) => (Some(ProjectProblem::Missing), false, switches),
            problem => (problem, is_untrusted, switches),
        })
    }

    async fn carry_out(
        &self,
        turn: &Turn,
        look: Look,
        plan: Plan,
    ) -> Result<Option<ProjectProblem>, String> {
        if plan.paths.is_empty() && stale(&look.before.hidden, &plan.written).is_empty() {
            if plan.written != look.before || !look.is_known {
                self.save(plan.written).await?;
            }
            return Ok(plan.problem);
        }
        let (subject, held, paths) = (self.clone(), turn.clone(), plan.paths.clone());
        let checked = blocking(move || {
            let _held = held;
            let kinds = &subject.inner.settings.kinds;
            let accounts = AccountFolders::of(&subject.env, &subject.records, kinds);
            subject.place.check_paths(&paths, &accounts)
        });
        if let Err(problem) = checked.await? {
            return Ok(Some(problem));
        }
        let git = match self.ask_git(turn, &plan).await {
            Ok(git) => git,
            Err(problem) => return Ok(Some(problem)),
        };
        if !plan.paths.is_subset(&git.tracked) {
            self.ready_folders(turn, &look.switches).await?;
        }

        // Before anything is changed: after a stop in between this still says what may be the
        // Hub's.
        let mut now_saved = look.is_known.then(|| look.before.clone());
        if !plan.paths.is_subset(&git.tracked) {
            let mut may_be = look.before.clone().with(plan.written);
            may_be.hidden.extend(git.hide.iter().cloned());
            if now_saved.as_ref() != Some(&may_be) {
                self.save(may_be.clone()).await?;
                now_saved = Some(may_be);
            }
        }
        let shelf = self.inner.read_shelf().await;
        let (subject, held) = (self.clone(), turn.clone());
        let written = blocking(move || {
            let _held = (shelf, held);
            subject.write(&look, &git)
        });
        let (written, problem) = written.await?;
        if now_saved.as_ref() != Some(&written) {
            self.save(written).await?;
        }
        Ok(problem)
    }

    /// What Git has to do with the paths of `plan`.
    async fn ask_git(&self, turn: &Turn, plan: &Plan) -> Result<Git, ProjectProblem> {
        let Some(repo) = self.repo()? else {
            return Ok(Git::default());
        };
        let failed = |why: String| ProjectProblem::failed(&why);
        let exclude = repo.exclude().await.map_err(failed)?;
        let tracked = match plan.paths.is_empty() {
            true => BTreeSet::new(),
            false => repo.tracked(&plan.paths).await.map_err(failed)?,
        };
        let made = made(&plan.written);
        let lines = made.difference(&tracked).map(|path| line_of(path));
        let lines: BTreeSet<String> = lines.collect();
        let (file, held) = (exclude.clone(), turn.clone());
        // One that is there already is the user's, or was written down as the Hub's before.
        let hide = blocking(move || {
            let _held = held;
            file.missing(lines)
        });
        Ok(Git {
            hide: hide.await.map_err(failed)??,
            exclude: Some(exclude),
            tracked,
        })
    }

    /// Makes the folders the plugins that are on are copied from, for an agent that needs them.
    async fn ready_folders(&self, turn: &Turn, switches: &Switches) -> Result<(), String> {
        if !self.driver.get().uses_folders() {
            return Ok(());
        }
        let on = switches.iter().filter(|(_, on)| **on);
        let on: Vec<String> = on.map(|(name, _)| name.clone()).collect();
        let shelf = self.inner.read_shelf().await;
        let (inner, held) = (self.inner.clone(), turn.clone());
        let old = blocking(move || {
            let _held = (shelf, held);
            let folders = inner.switch_folders();
            let is_old = |name: &String| !folders.is_current(name);
            on.into_iter().filter(is_old).collect::<Vec<String>>()
        });
        let old = old.await?;
        if old.is_empty() {
            return Ok(());
        }
        let shelf = self.inner.write_shelf().await;
        let (subject, held) = (self.clone(), turn.clone());
        blocking(move || {
            let _held = (shelf, held);
            let inner = &subject.inner;
            let (key, kind) = (subject.place.key(), subject.kind.kind());
            let is_told = inner.project_sync.has_failed(key, kind);
            for name in &old {
                // The driver sees that it is not ready.
                if let Err(why) = inner.switch_folders().make_on(name, subject.driver.get())
                    && !is_told
                {
                    let line = format!("plugins: {}", mask(&why));
                    inner.settings.log.error(&line);
                }
            }
        })
        .await
    }

    /// What the Hub has in the project then. Blocks.
    fn write(&self, look: &Look, git: &Git) -> (Written, Option<ProjectProblem>) {
        let work = self.inner.work();
        let mut before = look.before.clone();
        let change = |add: &BTreeSet<String>, take: &BTreeSet<String>| match &git.exclude {
            Some(exclude) => exclude.change(add, take, &work),
            None => Ok(()),
        };
        // First, so that Git sees none of it.
        if let Err(problem) = change(&git.hide, &BTreeSet::new()) {
            return (before, Some(problem));
        }
        before.hidden.extend(git.hide.iter().cloned());
        let driver = self.driver.get();
        let written = self.at(&git.tracked, |at| {
            driver.write_project(at, &look.switches, &before)
        });
        let (mut written, problem) = match written {
            Ok(written) => (written, None),
            Err(NotWritten { problem, written }) => (*written, Some(problem)),
        };
        // What the Hub does not have there any more is not to hide a file of the team's later.
        let stale = stale(&before.hidden, &written);
        written.hidden = before.hidden;
        match change(&BTreeSet::new(), &stale) {
            Ok(()) => {
                written.hidden.retain(|line| !stale.contains(line));
                (written, problem)
            }
            Err(why) => (written, problem.or(Some(why))),
        }
    }
}

/// What Git says about the paths of a plan.
#[derive(Default)]
struct Git {
    tracked: BTreeSet<String>,
    /// The lines to add to `exclude`.
    hide: BTreeSet<String>,
    /// `None` outside a repository.
    exclude: Option<Exclude>,
}

/// The files and folders in `written` that the Hub made.
fn made(written: &Written) -> BTreeSet<String> {
    let files = written.files.iter().filter(|(_, is_ours)| **is_ours);
    let files = files.map(|(path, _)| path.clone());
    files.chain(written.copies.iter().cloned()).collect()
}

/// Those of the `hidden` lines that hide nothing the Hub made.
fn stale(hidden: &BTreeSet<String>, written: &Written) -> BTreeSet<String> {
    let needed: BTreeSet<String> = made(written).iter().map(|path| line_of(path)).collect();
    hidden.difference(&needed).cloned().collect()
}

impl ProjectPlugins {
    /// Starts to look at the projects, and has every open page told when their list changes. Call
    /// it once.
    pub(crate) fn start(&self) {
        let inner = Arc::downgrade(&self.inner);
        self.folders.on_projects(move || {
            if let Some(inner) = inner.upgrade() {
                inner.publish(true);
                inner.project_sync.wake();
            }
        });
        // Weak: the task is in what it would keep alive.
        let (inner, folders) = (Arc::downgrade(&self.inner), Arc::downgrade(&self.folders));
        let wake = self.inner.project_sync.wake.clone();
        self.inner.project_sync.wake();
        self.inner.lock().tasks.spawn(async move {
            loop {
                wake.notified().await;
                let (Some(inner), Some(folders)) = (inner.upgrade(), folders.upgrade()) else {
                    return;
                };
                let plugins = ProjectPlugins { inner, folders };
                if let Err(e) = plugins.round().await {
                    plugins.inner.internal(e);
                }
            }
        });
    }

    /// The projects of the sessions in the list, by name. Runs no git.
    pub(crate) async fn projects(&self) -> Result<Vec<ProjectView>, String> {
        let db = &self.inner.settings.db;
        let mut set = db.call(|c| projects::all(c)).await?;
        let listed = self.folders.projects().into_iter();
        let mut problems = self.inner.project_sync.problems().clone();
        let views = listed.map(|project| ProjectView {
            set: set.remove(&project.key).unwrap_or_default(),
            problems: problems.remove(&project.key).unwrap_or_default(),
            key: project.key,
            name: project.name,
            root: project.root.to_string_lossy().into_owned(),
        });
        Ok(views.collect())
    }

    pub(super) async fn records(&self) -> Result<Arc<Vec<Record>>, String> {
        let db = &self.inner.settings.db;
        let records = db.call(|c| Ok(registry::records(c))).await?;
        records.map(Arc::new).map_err(|e| e.to_string())
    }

    fn subject(
        &self,
        env: &AgentEnv,
        kind: &'static dyn AgentKind,
        records: &Arc<Vec<Record>>,
        place: Place,
        shared: Vec<String>,
    ) -> Subject {
        Subject {
            inner: self.inner.clone(),
            env: env.clone(),
            kind,
            driver: self.inner.driver(kind),
            records: records.clone(),
            place,
            shared,
        }
    }

    /// Waits until nobody else writes to a project, and keeps them from it until it is dropped.
    pub(super) async fn turn(&self) -> Turn {
        let writing = self.inner.project_sync.writing.clone();
        Arc::new(writing.lock_owned().await)
    }

    /// Brings the files in `place` to what is set for the agents of `kind`, and keeps what is wrong
    /// with them.
    async fn bring(
        &self,
        env: &AgentEnv,
        kind: &'static dyn AgentKind,
        records: &Arc<Vec<Record>>,
        place: Place,
        shared: Vec<String>,
    ) -> Result<Brought, String> {
        let turn = self.turn().await;
        let subject = self.subject(env, kind, records, place, shared);
        self.bring_in_turn(&turn, &subject).await
    }

    /// [`ProjectPlugins::bring`] for whoever has the `turn`.
    pub(super) async fn write_in_turn(
        &self,
        turn: &Turn,
        kind: &str,
        place: &Place,
    ) -> Result<Brought, String> {
        let env = self.inner.settings.agent_env.as_ref();
        let (Some(env), Some(kind)) = (env, self.inner.settings.kinds.find(kind)) else {
            return Ok(Brought::default());
        };
        let records = self.records().await?;
        let shared = self.shared_with(place.key()).await?;
        let subject = self.subject(env, kind, &records, place.clone(), shared);
        self.bring_in_turn(turn, &subject).await
    }

    async fn bring_in_turn(&self, turn: &Turn, subject: &Subject) -> Result<Brought, String> {
        let inner = &self.inner;
        if inner.lock().stopping {
            return Ok(Brought::default());
        }
        let (problem, is_untrusted, switches) = subject.bring(turn).await?;
        let mut codes: Codes = problem.iter().map(ProjectProblem::code).collect();
        if is_untrusted {
            codes.push(ProjectProblem::Untrusted.code());
        }
        let key = subject.place.key();
        let old = inner.project_sync.keep(key, subject.kind.kind(), &codes);
        let is_new = old != codes;
        // Once: it is found again every minute.
        if let Some(ProjectProblem::Failed(why)) = &problem
            && is_new
        {
            let line = format!("plugins: couldn't write a project's files: {why}");
            inner.settings.log.error(&line);
        }
        Ok(Brought {
            problem,
            switches,
            codes,
            is_new,
        })
    }

    /// See [`Subject::shared`].
    async fn shared_with(&self, key: &str) -> Result<Vec<String>, String> {
        let listed = self.folders.projects();
        let mut shared = blocking(move || shared(&listed)).await?;
        Ok(shared.remove(key).unwrap_or_default())
    }

    /// Whether the files in `place` could say of each of `plugins` that it is on for the agents of
    /// `kind`, and which of `files` there Git tracks. Changes nothing, and asks git once.
    pub(super) async fn try_on(
        &self,
        kind: &str,
        place: &Place,
        mut files: BTreeSet<String>,
        plugins: BTreeSet<String>,
    ) -> Result<Tried, String> {
        let inner = &self.inner;
        let (Some(env), Some(kind)) = (&inner.settings.agent_env, inner.settings.kinds.find(kind))
        else {
            return Ok(Tried::default());
        };
        let shared = self.shared_with(place.key()).await?;
        let subject = self.subject(env, kind, &self.records().await?, place.clone(), shared);
        let shelf = inner.read_shelf().await;
        let looker = subject.clone();
        let looked = blocking(move || {
            let _shelf = shelf;
            Ok::<_, String>((looker.place.check().is_ok(), looker.try_on(plugins)?))
        });
        let (is_there, plans) = looked.await??;

        files.extend(plans.values().flatten().flatten().cloned());
        let tracked = match subject.repo() {
            Ok(Some(repo)) if is_there => repo.tracked(&files).await,
            Ok(_) => Ok(BTreeSet::new()),
            Err(ProjectProblem::Failed(why)) => Err(why),
            Err(problem) => Err(problem.code().to_string()),
        };
        let problem_of = |paths: Result<BTreeSet<String>, ProjectProblem>| match (paths, &tracked) {
            (Err(problem), _) => Some(problem),
            // Nobody can tell which are the team's.
            (Ok(_), Err(why)) => Some(ProjectProblem::failed(why)),
            (Ok(paths), Ok(tracked)) if !paths.is_disjoint(tracked) => {
                Some(ProjectProblem::Tracked)
            }
            (Ok(_), Ok(_)) => None,
        };
        let problems = plans.into_iter();
        let problems = problems.filter_map(|(name, paths)| Some((name, problem_of(paths)?)));
        let problems: BTreeMap<String, ProjectProblem> = problems.collect();
        let mut failed = problems.values().filter_map(|problem| match problem {
            ProjectProblem::Failed(why) => Some(why),
            _ => None,
        });
        // They nearly always have the same reason.
        if let Some(why) = failed.next() {
            let line = format!("plugins: a project's files can't be written: {why}");
            inner.settings.log.error(&line);
        }
        Ok(Tried {
            tracked: tracked.unwrap_or_default(),
            problems,
        })
    }

    /// [`ProjectPlugins::bring`] for the project with the key `key`, when it has sessions here.
    pub(super) async fn write_files(&self, kind: &str, key: &str) -> Result<Codes, String> {
        let settings = &self.inner.settings;
        let env = settings.agent_env.as_ref();
        let place = Place::listed(&self.folders.projects(), key);
        let (Some(env), Some(place), Some(kind)) = (env, place, settings.kinds.find(kind)) else {
            return Ok(Codes::new());
        };
        let records = self.records().await?;
        let shared = self.shared_with(key).await?;
        let brought = self.bring(env, kind, &records, place, shared).await?;
        Ok(brought.codes)
    }

    /// Looks at every project once. What goes wrong with one does not keep the others waiting.
    async fn round(&self) -> Result<(), String> {
        let inner = &self.inner;
        // Before the projects are read: a request can find a problem in one that is newer.
        let known = inner.project_sync.problems().clone();
        let kinds = inner.settings.kinds.clone();
        let forgotten = inner.settings.db.call(move |c| {
            let tx = c.transaction()?;
            for kind in kinds.iter() {
                forget_kind(&tx, kind.kind())?;
            }
            tx.commit()
        });
        forgotten.await?;
        let Some(env) = &inner.settings.agent_env else {
            return Ok(());
        };
        let records = self.records().await?;
        let is_registered = |kind: &str| records.iter().any(|record| record.kind == kind);
        let listed = self.folders.projects();

        let mut to_do = Vec::new();
        let kinds = inner.settings.kinds.iter();
        for kind in kinds.filter(|kind| is_registered(kind.kind())) {
            let places = listed.iter();
            let places = places.filter_map(|project| Place::listed(&listed, &project.key));
            to_do.extend(places.map(|place| (kind, place)));
        }
        let rows = inner.settings.db.call(|c| all(c)).await?;
        for row in rows {
            // Of a kind this version does not have: left alone.
            let Some(kind) = inner.settings.kinds.find(&row.kind) else {
                continue;
            };
            let place = Place::listed(&listed, &row.project);
            if place.is_none() || !is_registered(&row.kind) {
                to_do.extend(self.left(row, place).await?.map(|place| (kind, place)));
            }
        }

        let is_looked_at = |project: &str, kind: &str| {
            let mut to_do = to_do.iter();
            to_do.any(|(of, place)| of.kind() == kind && place.key() == project)
        };
        inner.project_sync.forget(&known, is_looked_at);

        let shared = blocking(move || shared(&listed)).await?;
        let mut is_new = false;
        for (kind, place) in to_do {
            let shared = shared.get(place.key()).cloned().unwrap_or_default();
            match self.bring(env, kind, &records, place, shared).await {
                Ok(brought) => is_new |= brought.is_new,
                Err(e) => {
                    inner.internal(e);
                }
            }
        }
        if is_new {
            inner.publish(true);
        }
        Ok(())
    }

    /// Where something is to be taken out of what the Hub left in a project that nobody works in
    /// here, or for a kind of agent that nobody has: `None` when it is to stay.
    async fn left(&self, row: Row, listed: Option<Place>) -> Result<Option<Place>, String> {
        let shelf = self.inner.read_shelf().await;
        let inner = self.inner.clone();
        let left = blocking(move || {
            let _shelf = shelf;
            let place = listed.unwrap_or_else(|| Place::written(&row.project, &row.root));
            let db = &inner.settings.db;
            let installed = package::installed(&inner.store());
            let is_needed = db.call_blocking(|c| {
                let sql = "SELECT EXISTS (SELECT 1 FROM agents WHERE kind = ?1)";
                if !c.query_row(sql, [&row.kind], |r| r.get(0))? {
                    return Ok(true);
                }
                // The line of a file that went could not be taken out with it.
                if !stale(&row.written.hidden, &row.written).is_empty() {
                    return Ok(true);
                }
                for plugin in &row.written.plugins {
                    if in_store(&installed, plugin).is_none() || removals::is_marked(c, plugin)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            })?;
            // Not before: a folder that is only away for a while, as on a drive, comes back.
            if is_needed && !place.root().is_dir() {
                db.call_blocking(|c| delete(c, &row.kind, &row.project))?;
                return Ok(None);
            }
            Ok(is_needed.then_some(place))
        });
        left.await?
    }
}

#[cfg(test)]
mod tests;
