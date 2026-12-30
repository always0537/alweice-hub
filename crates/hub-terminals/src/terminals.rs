use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use hub_base::caller::{Caller, Launch, Owner, new_owner};
use hub_base::clock::Clock;
use hub_base::log::Log;
use hub_base::{Db, PartEnv};
use hub_folders::{FolderView, Folders, Follower};
use hub_platform::pty::{Open, Opened, Pty, PtyHost, ShellInfo};
use rusqlite::Connection;
use serde::Serialize;

use crate::Deps;
use crate::db::{self, EndReason, LastUsed, Record};
use crate::errors::TerminalError;
use crate::output;
use crate::screen::Screen;

const FIRST_COLS: u16 = 80;
const FIRST_ROWS: u16 = 24;
const HISTORY_LINES: usize = 10_000;

const FOLDER_VARIABLE: &str = "ALWEICE_HUB_TERMINAL";

fn names(ptys: &[Arc<dyn Pty>]) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for pty in ptys {
        names.extend(pty.programs()?.into_iter().map(|program| program.name));
    }
    Ok(names)
}

pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TerminalView {
    pub(crate) id: String,
    name: String,
    shell: String,
    cwd: String,
    folder: FolderView,
    state: &'static str,
    busy: bool,
    end_reason: Option<&'static str>,
    owner: Option<String>,
    created_at: i64,
    last_typed_at: Option<i64>,
    pinned_at: Option<i64>,
}

pub type SharedScreen = Arc<Mutex<Screen>>;

type Launched = (TerminalView, Option<Launch>);

pub(crate) struct Options {
    pub(crate) shells: Vec<ShellInfo>,
    pub(crate) last: LastUsed,
}

struct Run {
    pty: Arc<dyn Pty>,
    owner: Owner,
}

struct State {
    record: Record,
    run: Option<Run>,
    left: Vec<Arc<dyn Pty>>,
    screen: Option<SharedScreen>,
    is_removed: bool,
}

enum Sign {
    ShellExited,
    LostSight(String),
}

struct Terminal {
    id: String,
    shell: String,
    cwd: PathBuf,
    turn: Mutex<()>,
    state: Mutex<State>,
}

impl Terminal {
    fn new(record: Record) -> Arc<Terminal> {
        Arc::new(Terminal {
            id: record.id.clone(),
            shell: record.shell.clone(),
            cwd: PathBuf::from(&record.cwd),
            turn: Mutex::default(),
            state: Mutex::new(State {
                record,
                run: None,
                left: Vec::new(),
                screen: None,
                is_removed: false,
            }),
        })
    }

    fn follower(&self) -> Follower {
        Follower::Terminal(self.id.clone())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn state_if_there(&self) -> Result<MutexGuard<'_, State>, TerminalError> {
        let state = self.state();
        if state.is_removed {
            return Err(TerminalError::NotFound);
        }
        Ok(state)
    }

    fn runs(&self, pty: &Arc<dyn Pty>) -> bool {
        let state = self.state();
        state
            .run
            .as_ref()
            .is_some_and(|run| Arc::ptr_eq(&run.pty, pty))
    }
}

impl State {
    fn ptys(&self) -> Vec<Arc<dyn Pty>> {
        let running = self.run.iter().map(|run| &run.pty);
        running.chain(&self.left).cloned().collect()
    }

    fn view(&self, folder: FolderView) -> TerminalView {
        let record = self.record.clone();
        TerminalView {
            id: record.id,
            name: record.name,
            shell: record.shell,
            cwd: record.cwd,
            folder,
            state: match self.run {
                Some(_) => "running",
                None => "ended",
            },
            busy: false,
            end_reason: record.end_reason.map(EndReason::as_str),
            owner: self.run.as_ref().map(|run| run.owner.label()),
            created_at: record.created_at,
            last_typed_at: record.last_typed_at,
            pinned_at: record.pinned_at,
        }
    }
}

/// Its methods wait for the database, the disk and the shells, except the async ones.
pub struct Terminals {
    db: Db,
    log: Log,
    clock: Arc<dyn Clock>,
    folders: Arc<Folders>,
    pty: Arc<dyn PtyHost>,
    home: PathBuf,
    data_dir: PathBuf,
    list: Mutex<BTreeMap<String, Arc<Terminal>>>,
}

impl Terminals {
    pub(crate) async fn load(env: &PartEnv, deps: Deps) -> Result<Arc<Terminals>, String> {
        let records = env.db.call(|conn| {
            db::end_all_running(conn)?;
            db::list(conn)
        });
        let terminals = records.await?.into_iter().map(Terminal::new);
        let list: BTreeMap<_, _> = terminals.map(|t| (t.id.clone(), t)).collect();
        for terminal in list.values() {
            deps.folders.track(&terminal.follower(), &terminal.cwd);
        }
        Ok(Arc::new(Terminals {
            db: env.db.clone(),
            log: env.log.clone(),
            clock: env.clock.clone(),
            folders: deps.folders,
            pty: deps.pty,
            home: env.config.home.clone().unwrap_or_default(),
            data_dir: env.config.data_dir.clone(),
            list: Mutex::new(list),
        }))
    }

    pub fn screen(&self, id: &str) -> Option<SharedScreen> {
        self.find(id).ok()?.state().screen.clone()
    }

    pub(crate) fn log(&self) -> &Log {
        &self.log
    }

    fn all(&self) -> Vec<Arc<Terminal>> {
        lock(&self.list).values().cloned().collect()
    }

    fn find(&self, id: &str) -> Result<Arc<Terminal>, TerminalError> {
        let found = lock(&self.list).get(id).cloned();
        found.ok_or(TerminalError::NotFound)
    }

    fn view(&self, terminal: &Terminal) -> TerminalView {
        let folder = self.folders.get(&terminal.cwd);
        terminal.state().view(folder)
    }

    pub(crate) fn views(&self) -> Vec<TerminalView> {
        self.all().iter().map(|t| self.view(t)).collect()
    }

    pub(crate) fn options(&self) -> Result<Options, TerminalError> {
        let last = self.db.call_blocking(|conn| db::last_used(conn));
        Ok(Options {
            shells: self.pty.shells(),
            last: last.map_err(TerminalError::Internal)?,
        })
    }

    pub(crate) fn create(
        self: &Arc<Self>,
        shell: &str,
        cwd: &str,
        caller: &Caller,
    ) -> Result<Launched, TerminalError> {
        let cwd = hub_platform::normalize_dir(cwd, &self.home)
            .map_err(|_| TerminalError::FolderNotFound)?;
        let shell = self.startable(shell, &cwd)?;
        let record = Record {
            id: ulid::Ulid::new().to_string(),
            name: shell.name,
            shell: shell.id.to_string(),
            cwd: cwd.to_string_lossy().into_owned(),
            created_at: self.clock.now(),
            last_typed_at: None,
            pinned_at: None,
            end_reason: None,
        };
        let terminal = Terminal::new(record);
        let _turn = lock(&terminal.turn);
        self.launch(&terminal, caller, db::insert)?;
        let launched = self.launched(&terminal);
        lock(&self.list).insert(terminal.id.clone(), terminal.clone());
        self.folders.track(&terminal.follower(), &terminal.cwd);
        Ok(launched)
    }

    fn startable(&self, shell: &str, cwd: &Path) -> Result<ShellInfo, TerminalError> {
        if !cwd.is_dir() {
            return Err(TerminalError::FolderNotFound);
        }
        let mut shells = self.pty.shells().into_iter();
        let found = shells.find(|there| there.id == shell);
        found.ok_or(TerminalError::ShellNotFound)
    }

    pub(crate) fn start(
        self: &Arc<Self>,
        id: &str,
        caller: &Caller,
    ) -> Result<Launched, TerminalError> {
        let terminal = self.find(id)?;
        let _turn = lock(&terminal.turn);
        if terminal.state_if_there()?.run.is_some() {
            return Err(TerminalError::AlreadyRunning);
        }
        self.startable(&terminal.shell, &terminal.cwd)?;
        self.launch(&terminal, caller, db::save_started)?;
        Ok(self.launched(&terminal))
    }

    fn launch(
        self: &Arc<Self>,
        terminal: &Arc<Terminal>,
        caller: &Caller,
        save: fn(&mut Connection, &Record) -> rusqlite::Result<()>,
    ) -> Result<(), TerminalError> {
        let id = &terminal.id;
        let (pty, screen) = self.open(terminal).map_err(|e| {
            self.log
                .error(&format!("Couldn't start terminal {id}: {e}"));
            TerminalError::StartFailed(e.to_string())
        })?;
        let run = Run {
            pty: pty.clone(),
            owner: new_owner(caller),
        };
        let saved = self.db.call_blocking(|conn| {
            let mut state = terminal.state();
            let mut record = state.record.clone();
            record.end_reason = None;
            save(conn, &record)?;
            state.record = record;
            state.screen = Some(screen);
            state.run = Some(run);
            Ok(())
        });
        if let Err(e) = saved {
            self.end(terminal, &*pty);
            return Err(TerminalError::Internal(e));
        }
        let (shell, cwd) = (&terminal.shell, terminal.cwd.display());
        self.log
            .info(&format!("Terminal {id} started: {shell} in {cwd}"));
        Ok(())
    }

    fn open(
        self: &Arc<Self>,
        terminal: &Arc<Terminal>,
    ) -> io::Result<(Arc<dyn Pty>, SharedScreen)> {
        let env: [(&str, &OsStr); 1] = [(FOLDER_VARIABLE, self.data_dir.as_os_str())];
        let Opened {
            pty,
            reader,
            writer,
        } = self.pty.open(&Open {
            shell: &terminal.shell,
            cwd: &terminal.cwd,
            cols: FIRST_COLS,
            rows: FIRST_ROWS,
            env: &env,
        })?;
        let screen = Screen::new(FIRST_COLS, FIRST_ROWS, HISTORY_LINES);
        let screen = Arc::new(Mutex::new(screen));
        let shown = screen.clone();
        let on_lost = self.on_sign(terminal, &pty);
        let followed = output::follow(reader, writer, shown, |why| on_lost(Sign::LostSight(why)))
            .and_then(|()| self.wait_for_exit(terminal, &pty));
        if let Err(e) = followed {
            self.end(terminal, &*pty);
            return Err(e);
        }
        Ok((pty, screen))
    }

    fn on_sign(
        self: &Arc<Self>,
        terminal: &Arc<Terminal>,
        pty: &Arc<dyn Pty>,
    ) -> impl FnOnce(Sign) + Send + 'static {
        let (terminals, terminal, pty) = (Arc::downgrade(self), terminal.clone(), pty.clone());
        move |sign| {
            if let Some(terminals) = terminals.upgrade() {
                terminals.finish(&terminal, &pty, sign);
            }
        }
    }

    fn wait_for_exit(
        self: &Arc<Self>,
        terminal: &Arc<Terminal>,
        pty: &Arc<dyn Pty>,
    ) -> io::Result<()> {
        let (shell, on_exit) = (pty.clone(), self.on_sign(terminal, pty));
        let wait = move || {
            on_exit(match shell.wait() {
                Ok(()) => Sign::ShellExited,
                Err(e) => Sign::LostSight(e.to_string()),
            });
        };
        let waiting = thread::Builder::new().name("terminal exit".to_string());
        waiting.spawn(wait).map(|_| ())
    }

    fn finish(&self, terminal: &Terminal, pty: &Arc<dyn Pty>, sign: Sign) {
        let _turn = lock(&terminal.turn);
        if !terminal.runs(pty) {
            return;
        }
        if let Sign::LostSight(why) = &sign {
            let id = &terminal.id;
            self.log
                .error(&format!("Lost sight of terminal {id}: {why}"));
        }
        let is_all_ended = self.end(terminal, &**pty);
        if is_all_ended || matches!(sign, Sign::ShellExited) {
            let left = (!is_all_ended).then(|| pty.clone());
            self.set_ended(terminal, EndReason::Exit, left);
        }
    }

    fn set_ended(&self, terminal: &Terminal, reason: EndReason, left: Option<Arc<dyn Pty>>) {
        {
            let mut state = terminal.state();
            state.run = None;
            state.left.extend(left);
            state.record.end_reason = Some(reason);
        }
        let id = &terminal.id;
        let save = |conn: &mut Connection| db::save(conn, &terminal.state().record);
        if let Err(e) = self.db.call_blocking(save) {
            self.log
                .error(&format!("Couldn't keep the end of terminal {id}: {e}"));
        }
        self.log
            .info(&format!("Terminal {id} ended: {}", reason.as_str()));
    }

    pub(crate) fn remove(&self, id: &str, force: bool) -> Result<(), TerminalError> {
        let terminal = self.find(id)?;
        let _turn = lock(&terminal.turn);
        let ptys = terminal.state_if_there()?.ptys();
        if !force {
            let programs = names(&ptys).map_err(|e| TerminalError::Internal(e.to_string()))?;
            if !programs.is_empty() {
                return Err(TerminalError::Busy(programs));
            }
        }
        self.end_all(&terminal, &ptys)?;
        let removed = self.db.call_blocking(|conn| {
            db::remove(conn, id)?;
            let mut state = terminal.state();
            state.is_removed = true;
            state.run = None;
            state.left.clear();
            Ok(())
        });
        removed.map_err(TerminalError::Internal)?;
        lock(&self.list).remove(id);
        self.folders.untrack(&terminal.follower());
        self.log.info(&format!("Terminal {id} removed"));
        Ok(())
    }

    fn end_all(&self, terminal: &Terminal, ptys: &[Arc<dyn Pty>]) -> Result<(), TerminalError> {
        let mut still_there = Vec::new();
        for pty in ptys {
            if !self.end(terminal, &**pty) {
                let programs = names(std::slice::from_ref(pty)).unwrap_or_default();
                if programs.is_empty() {
                    still_there.push(terminal.shell.clone());
                }
                still_there.extend(programs);
            }
        }
        if still_there.is_empty() {
            Ok(())
        } else {
            Err(TerminalError::EndFailed(still_there))
        }
    }

    fn end(&self, terminal: &Terminal, pty: &dyn Pty) -> bool {
        let ended = pty.end();
        if let Err(e) = &ended {
            let id = &terminal.id;
            self.log.error(&format!("Couldn't end terminal {id}: {e}"));
        }
        ended.is_ok()
    }

    fn launched(&self, terminal: &Terminal) -> Launched {
        let launch = terminal
            .state()
            .run
            .as_ref()
            .and_then(|run| run.owner.launch());
        (self.view(terminal), launch)
    }

    pub(crate) fn rename(&self, id: &str, name: &str) -> Result<TerminalView, TerminalError> {
        self.change(id, |record| record.name = name.to_string())
    }

    pub(crate) fn set_pinned(&self, id: &str, pinned: bool) -> Result<TerminalView, TerminalError> {
        let now = self.clock.now();
        self.change(id, |record| {
            record.pinned_at = pinned.then(|| record.pinned_at.unwrap_or(now));
        })
    }

    fn change(
        &self,
        id: &str,
        change: impl FnOnce(&mut Record),
    ) -> Result<TerminalView, TerminalError> {
        let terminal = self.find(id)?;
        let saved = self.db.call_blocking(|conn| {
            let Ok(mut state) = terminal.state_if_there() else {
                return Ok(Err(TerminalError::NotFound));
            };
            let mut changed = state.record.clone();
            change(&mut changed);
            db::save(conn, &changed)?;
            state.record = changed;
            Ok(Ok(()))
        });
        saved.map_err(TerminalError::Internal)??;
        Ok(self.view(&terminal))
    }

    pub(crate) fn take_over(&self, id: &str, caller: &Caller) -> Result<Launched, TerminalError> {
        let terminal = self.find(id)?;
        let _turn = lock(&terminal.turn);
        {
            let mut state = terminal.state_if_there()?;
            let run = state.run.as_mut().ok_or(TerminalError::HasEnded)?;
            if !run.owner.is(caller) {
                run.owner = new_owner(caller);
            }
        }
        Ok(self.launched(&terminal))
    }
}
