use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::log::Log;
use hub_base::{Db, PartEnv};
use hub_folders::{FolderView, Folders, Follower};
use hub_live::caller::{Caller, Launch, Owner, new_owner};
use hub_platform::pty::{Open, Opened, Pty, PtyHost, ShellInfo};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::Deps;
use crate::db::{self, EndReason, LastUsed, Record};
use crate::display::{Display, FIRST_SIZE, Size};
use crate::errors::TerminalError;
use crate::hooks::Hooks;
use crate::input::Input;
use crate::output;
use crate::viewer::Viewer;

#[cfg(test)]
pub(crate) mod tests;

const STOP_LIMIT: Duration = Duration::from_secs(3);

const FOLDER_VARIABLE: &str = "ALWEICE_HUB_TERMINAL";

pub(crate) const REMOVED: u16 = 4404;
const CONNECT_AGAIN: u16 = 4410;

const PATCH: &str = "terminal.patch";

fn tell_folder(bus: &Bus, id: &str, folder: &FolderView) {
    let data = json!({ "id": id, "folder": folder });
    bus.publish(PATCH, None, data);
}

fn names(ptys: &[Arc<dyn Pty>]) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for pty in ptys {
        names.extend(pty.programs()?.into_iter().map(|program| program.name));
    }
    Ok(names)
}

fn is_due(last: Option<Instant>, every: Duration) -> bool {
    last.is_none_or(|last| last.elapsed() >= every)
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

pub(crate) struct Watched {
    pub(crate) terminal: Arc<Terminal>,
    pub(crate) display: Arc<Display>,
    pub(crate) viewer: Arc<Viewer>,
}

type Launched = (TerminalView, Option<Launch>);

pub(crate) struct Options {
    pub(crate) shells: Vec<ShellInfo>,
    pub(crate) last: LastUsed,
}

struct Run {
    pty: Arc<dyn Pty>,
    owner: Owner,
    busy: bool,
    last_look: Option<bool>,
}

struct State {
    record: Record,
    run: Option<Run>,
    left: Vec<Arc<dyn Pty>>,
    display: Arc<Display>,
    typing_told: Option<Instant>,
    typing_kept: Option<Instant>,
    is_removed: bool,
}

enum Sign {
    ShellExited,
    LostSight(String),
}

pub(crate) struct Terminal {
    id: String,
    shell: String,
    cwd: PathBuf,
    turn: Mutex<()>,
    exit_watch: Mutex<Option<JoinHandle<()>>>,
    state: Mutex<State>,
}

impl Terminal {
    fn new(record: Record) -> Arc<Terminal> {
        let display = Arc::new(Display::without_screen(record.end_reason));
        Arc::new(Terminal {
            id: record.id.clone(),
            shell: record.shell.clone(),
            cwd: PathBuf::from(&record.cwd),
            turn: Mutex::default(),
            exit_watch: Mutex::default(),
            state: Mutex::new(State {
                record,
                run: None,
                left: Vec::new(),
                display,
                typing_told: None,
                typing_kept: None,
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
            busy: self.run.as_ref().is_some_and(|run| run.busy),
            end_reason: record.end_reason.map(EndReason::as_str),
            owner: self.run.as_ref().map(|run| run.owner.label()),
            created_at: record.created_at,
            last_typed_at: record.last_typed_at,
            pinned_at: record.pinned_at,
        }
    }
}

pub struct Terminals {
    db: Db,
    log: Log,
    clock: Arc<dyn Clock>,
    bus: Arc<Bus>,
    folders: Arc<Folders>,
    pty: Arc<dyn PtyHost>,
    home: PathBuf,
    data_dir: PathBuf,
    hooks: Hooks,
    list: Mutex<BTreeMap<String, Arc<Terminal>>>,
    stopping: RwLock<bool>,
}

impl Terminals {
    pub(crate) async fn load(
        env: &PartEnv,
        deps: Deps,
        hooks: Hooks,
    ) -> Result<Arc<Terminals>, String> {
        let records = env.db.call(|conn| {
            db::end_all_running(conn)?;
            db::list(conn)
        });
        let terminals = records.await?.into_iter().map(Terminal::new);
        let list: BTreeMap<_, _> = terminals.map(|t| (t.id.clone(), t)).collect();
        let bus = env.bus.clone();
        deps.folders
            .on_terminals(move |id, folder| tell_folder(&bus, id, folder));
        for terminal in list.values() {
            deps.folders.track(&terminal.follower(), &terminal.cwd);
        }
        Ok(Arc::new(Terminals {
            db: env.db.clone(),
            log: env.log.clone(),
            clock: env.clock.clone(),
            bus: env.bus.clone(),
            folders: deps.folders,
            pty: deps.pty,
            home: env.config.home.clone().unwrap_or_default(),
            data_dir: env.config.data_dir.clone(),
            hooks,
            list: Mutex::new(list),
            stopping: RwLock::new(false),
        }))
    }

    pub(crate) fn watch(&self, id: &str, caller: &Caller) -> Result<Watched, TerminalError> {
        let terminal = self.find(id)?;
        let state = terminal.state_if_there()?;
        let is_owner = state.run.as_ref().is_some_and(|run| run.owner.is(caller));
        let display = state.display.clone();
        let viewer = display.join(is_owner);
        drop(state);
        Ok(Watched {
            terminal,
            display,
            viewer,
        })
    }

    pub(crate) fn resize(&self, watched: &Watched, size: Size, claim: bool) {
        if let Err(e) = watched.display.sized(&watched.viewer, size, claim) {
            let id = &watched.terminal.id;
            self.log
                .error(&format!("Couldn't resize terminal {id}: {e}"));
        }
    }

    pub(crate) fn note_typing(&self, terminal: &Terminal) {
        let is_to_keep = {
            let mut state = terminal.state();
            if state.run.is_none() {
                return;
            }
            let now = self.clock.now();
            state.record.last_typed_at = Some(now);
            if is_due(state.typing_told, self.hooks.typed_told_every()) {
                state.typing_told = Some(Instant::now());
                let data = json!({ "id": terminal.id, "lastTypedAt": now });
                self.bus.publish(PATCH, None, data);
            }
            let is_to_keep = is_due(state.typing_kept, self.hooks.typed_kept_every());
            if is_to_keep {
                state.typing_kept = Some(Instant::now());
            }
            is_to_keep
        };
        if is_to_keep {
            let save = |conn: &mut Connection| db::save(conn, &terminal.state().record);
            if let Err(e) = self.db.call_blocking(save) {
                let id = &terminal.id;
                self.log
                    .error(&format!("Couldn't keep the use of terminal {id}: {e}"));
            }
        }
    }

    pub(crate) fn log(&self) -> &Log {
        &self.log
    }

    fn hold_off_stop(&self) -> Result<RwLockReadGuard<'_, bool>, TerminalError> {
        let stopping = self.stopping.read().unwrap_or_else(PoisonError::into_inner);
        if *stopping {
            return Err(TerminalError::StartFailed(
                "the Hub is stopping".to_string(),
            ));
        }
        Ok(stopping)
    }

    fn is_stopping(&self) -> bool {
        *self.stopping.read().unwrap_or_else(PoisonError::into_inner)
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

    fn tell(&self, kind: &str, terminal: &Terminal) -> TerminalView {
        let mut view = {
            let folder = self.folders.get(&terminal.cwd);
            let state = terminal.state();
            let view = state.view(folder);
            if !state.is_removed {
                self.bus.publish(kind, None, json!(view));
            }
            view
        };
        loop {
            let folder = self.folders.get(&terminal.cwd);
            if folder == view.folder {
                return view;
            }
            tell_folder(&self.bus, &terminal.id, &folder);
            view.folder = folder;
        }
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
        let _held_off = self.hold_off_stop()?;
        self.launch(&terminal, caller, db::insert)?;
        lock(&self.list).insert(terminal.id.clone(), terminal.clone());
        let launched = self.launched("terminal.added", &terminal);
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
        let _held_off = self.hold_off_stop()?;
        self.launch(&terminal, caller, db::save_started)?;
        Ok(self.launched("terminal.updated", &terminal))
    }

    fn launch(
        self: &Arc<Self>,
        terminal: &Arc<Terminal>,
        caller: &Caller,
        save: fn(&mut Connection, &Record) -> rusqlite::Result<()>,
    ) -> Result<(), TerminalError> {
        let id = &terminal.id;
        let (pty, display) = self.open(terminal).map_err(|e| {
            self.log
                .error(&format!("Couldn't start terminal {id}: {e}"));
            TerminalError::StartFailed(e.to_string())
        })?;
        let run = Run {
            pty: pty.clone(),
            owner: new_owner(caller),
            busy: false,
            last_look: None,
        };
        let saved = self.db.call_blocking(|conn| {
            let mut state = terminal.state();
            let mut record = state.record.clone();
            record.end_reason = None;
            save(conn, &record)?;
            state.record = record;
            let old = std::mem::replace(&mut state.display, display);
            old.send_everyone_away(CONNECT_AGAIN);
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
    ) -> io::Result<(Arc<dyn Pty>, Arc<Display>)> {
        let env: [(&str, &OsStr); 1] = [(FOLDER_VARIABLE, self.data_dir.as_os_str())];
        let Opened {
            pty,
            reader,
            writer,
        } = self.pty.open(&Open {
            shell: &terminal.shell,
            cwd: &terminal.cwd,
            cols: FIRST_SIZE.cols,
            rows: FIRST_SIZE.rows,
            env: &env,
        })?;
        let on_lost = self.on_sign(terminal, &pty);
        let followed = Input::to(writer).and_then(|input| {
            let display = Arc::new(Display::of(pty.clone(), input));
            output::follow(reader, display.clone(), |why| {
                on_lost(Sign::LostSight(why));
            })?;
            self.wait_for_exit(terminal, &pty)?;
            Ok(display)
        });
        match followed {
            Ok(display) => Ok((pty, display)),
            Err(e) => {
                self.end(terminal, &*pty);
                Err(e)
            }
        }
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
        *lock(&terminal.exit_watch) = Some(waiting.spawn(wait)?);
        Ok(())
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
        let is_stopping = self.is_stopping();
        let is_all_ended = !is_stopping && self.end(terminal, &**pty);
        if is_all_ended || is_stopping || matches!(sign, Sign::ShellExited) {
            let left = (!is_all_ended).then(|| pty.clone());
            let reason = if self.is_stopping() {
                EndReason::HubStopped
            } else {
                EndReason::Exit
            };
            self.set_ended(terminal, reason, left);
        }
    }

    fn set_ended(&self, terminal: &Terminal, reason: EndReason, left: Option<Arc<dyn Pty>>) {
        {
            let mut state = terminal.state();
            state.run = None;
            state.display.end(reason, left.is_none());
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
        self.tell("terminal.updated", terminal);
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
            state.display.send_everyone_away(REMOVED);
            Ok(())
        });
        removed.map_err(TerminalError::Internal)?;
        lock(&self.list).remove(id);
        self.folders.untrack(&terminal.follower());
        self.bus
            .publish("terminal.removed", None, json!({ "id": id }));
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

    fn launched(&self, kind: &str, terminal: &Terminal) -> Launched {
        let launch = terminal
            .state()
            .run
            .as_ref()
            .and_then(|run| run.owner.launch());
        (self.tell(kind, terminal), launch)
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
            let is_changed = changed != state.record;
            if is_changed {
                db::save(conn, &changed)?;
                state.record = changed;
            }
            Ok(Ok(is_changed))
        });
        Ok(match saved.map_err(TerminalError::Internal)?? {
            true => self.tell("terminal.updated", &terminal),
            false => self.view(&terminal),
        })
    }

    pub(crate) fn take_over(&self, id: &str, caller: &Caller) -> Result<Launched, TerminalError> {
        let terminal = self.find(id)?;
        let _turn = lock(&terminal.turn);
        {
            let mut state = terminal.state_if_there()?;
            let run = state.run.as_mut().ok_or(TerminalError::HasEnded)?;
            if run.owner.is(caller) {
                let launch = run.owner.launch();
                drop(state);
                return Ok((self.view(&terminal), launch));
            }
            run.owner = new_owner(caller);
            state.display.send_everyone_away(CONNECT_AGAIN);
        }
        Ok(self.launched("terminal.updated", &terminal))
    }

    pub(crate) fn is_any_running(&self) -> bool {
        self.all().iter().any(|t| t.state().run.is_some())
    }

    pub(crate) fn look_at_programs(&self) {
        for terminal in self.all() {
            let running = terminal.state().run.as_ref().map(|run| run.pty.clone());
            let Some(pty) = running else { continue };
            let Ok(programs) = pty.programs() else {
                continue;
            };
            let is_busy = !programs.is_empty();
            let mut state = terminal.state();
            let run = state.run.as_mut();
            let Some(run) = run.filter(|run| Arc::ptr_eq(&run.pty, &pty)) else {
                continue;
            };
            let is_seen_twice = run.last_look.replace(is_busy) == Some(is_busy);
            if is_seen_twice && run.busy != is_busy {
                run.busy = is_busy;
                let data = json!({ "id": terminal.id, "busy": is_busy });
                self.bus.publish(PATCH, None, data);
            }
        }
    }

    pub async fn shutdown(self: &Arc<Self>) {
        let (done, all_ended) = oneshot::channel();
        let terminals = self.clone();
        // Dropping a Tokio runtime waits for its blocking tasks, however long they take.
        thread::spawn(move || {
            terminals.stop();
            drop(terminals);
            let _ = done.send(());
        });
        if tokio::time::timeout(STOP_LIMIT, all_ended).await.is_err() {
            self.log.error("Not every terminal ended in time");
        }
    }

    fn stop(&self) {
        *self
            .stopping
            .write()
            .unwrap_or_else(PoisonError::into_inner) = true;
        let terminals = self.all();
        thread::scope(|ends| {
            for terminal in &terminals {
                ends.spawn(|| self.end_for_stop(terminal));
            }
            let save = |conn: &mut Connection| {
                let tx = conn.transaction()?;
                for terminal in &terminals {
                    let state = terminal.state();
                    if state.run.is_some() {
                        db::save(&tx, &state.record)?;
                    }
                }
                db::end_all_running(&tx)?;
                tx.commit()
            };
            if let Err(e) = self.db.call_blocking(save) {
                self.log
                    .error(&format!("Couldn't keep the end of the terminals: {e}"));
            }
        });
    }

    fn end_for_stop(&self, terminal: &Terminal) {
        let ptys = terminal.state().ptys();
        let is_all_ended = thread::scope(|scope| {
            let end = |pty: &Arc<dyn Pty>| {
                let pty = pty.clone();
                scope.spawn(move || self.end(terminal, &*pty))
            };
            let ends: Vec<_> = ptys.iter().map(end).collect();
            ends.into_iter().all(|end| end.join().unwrap_or(false))
        });
        let exit_watch = lock(&terminal.exit_watch).take();
        if let Some(exit_watch) = exit_watch.filter(|_| is_all_ended) {
            let _ = exit_watch.join();
        }
    }
}
