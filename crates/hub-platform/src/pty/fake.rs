use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use super::{Open, Opened, Program, Pty, PtyHost, ShellInfo, closed, no_such_shell, still_running};

#[derive(Debug, Clone, Default)]
pub struct FakePtyHost(Arc<Mutex<HostState>>);

#[derive(Debug)]
struct HostState {
    shells: Vec<ShellInfo>,
    fail_open: Option<String>,
    opened: Vec<FakePty>,
}

impl Default for HostState {
    fn default() -> HostState {
        let shell = |id, name: &str| ShellInfo {
            id,
            name: name.to_string(),
        };
        HostState {
            shells: vec![shell("powershell", "PowerShell"), shell("cmd", "cmd")],
            fail_open: None,
            opened: Vec::new(),
        }
    }
}

impl FakePtyHost {
    fn state(&self) -> MutexGuard<'_, HostState> {
        self.0.lock().unwrap()
    }

    pub fn set_shells(&self, shells: Vec<ShellInfo>) {
        self.state().shells = shells;
    }

    pub fn fail_open(&self, reason: Option<String>) {
        self.state().fail_open = reason;
    }

    pub fn opened(&self) -> Vec<FakePty> {
        self.state().opened.clone()
    }
}

impl PtyHost for FakePtyHost {
    fn shells(&self) -> Vec<ShellInfo> {
        self.state().shells.clone()
    }

    fn open(&self, o: &Open) -> io::Result<Opened> {
        let mut state = self.state();
        if let Some(reason) = &state.fail_open {
            return Err(io::Error::other(reason.clone()));
        }
        if !state.shells.iter().any(|s| s.id == o.shell) {
            return Err(no_such_shell(o.shell));
        }
        let pty = FakePty(Arc::new(Shared {
            shell: o.shell.to_string(),
            cwd: o.cwd.to_path_buf(),
            env: o
                .env
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_os_string()))
                .collect(),
            state: Mutex::new(PtyState {
                sizes: vec![(o.cols, o.rows)],
                ..PtyState::default()
            }),
            changed: Condvar::new(),
        }));
        state.opened.push(pty.clone());
        Ok(Opened {
            pty: Arc::new(Handle(pty.clone())),
            reader: Box::new(Reader(pty.clone())),
            writer: Box::new(Writer(pty)),
        })
    }
}

#[derive(Debug, Clone)]
pub struct FakePty(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    shell: String,
    cwd: PathBuf,
    env: Vec<(String, OsString)>,
    state: Mutex<PtyState>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct PtyState {
    sizes: Vec<(u16, u16)>,
    output: VecDeque<u8>,
    written: Vec<u8>,
    hold_writes: bool,
    programs: Vec<Program>,
    refuse_to_end: bool,
    ends: usize,
    exited: bool,
    closed: bool,
}

impl FakePty {
    fn state(&self) -> MutexGuard<'_, PtyState> {
        self.0.state.lock().unwrap()
    }

    fn change(&self, f: impl FnOnce(&mut PtyState)) {
        f(&mut self.state());
        self.0.changed.notify_all();
    }

    fn wait_for(&self, ready: impl Fn(&PtyState) -> bool) -> MutexGuard<'_, PtyState> {
        self.0
            .changed
            .wait_while(self.state(), |s| !ready(s))
            .unwrap()
    }

    pub fn shell(&self) -> String {
        self.0.shell.clone()
    }

    pub fn cwd(&self) -> PathBuf {
        self.0.cwd.clone()
    }

    pub fn env(&self) -> Vec<(String, OsString)> {
        self.0.env.clone()
    }

    pub fn sizes(&self) -> Vec<(u16, u16)> {
        self.state().sizes.clone()
    }

    pub fn print(&self, bytes: &[u8]) {
        self.change(|s| s.output.extend(bytes));
    }

    pub fn written(&self) -> Vec<u8> {
        self.state().written.clone()
    }

    pub fn hold_writes(&self, on: bool) {
        self.change(|s| s.hold_writes = on);
    }

    pub fn set_programs(&self, programs: Vec<Program>) {
        self.change(|s| s.programs = programs);
    }

    pub fn refuse_to_end(&self, on: bool) {
        self.change(|s| s.refuse_to_end = on);
    }

    pub fn exit(&self) {
        self.change(|s| s.exited = true);
    }

    pub fn ends(&self) -> usize {
        self.state().ends
    }
}

struct Handle(FakePty);

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.change(|s| s.closed = true);
    }
}

impl Pty for Handle {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let mut state = self.0.state();
        if state.closed {
            return Err(closed());
        }
        state.sizes.push((cols, rows));
        Ok(())
    }

    fn programs(&self) -> io::Result<Vec<Program>> {
        Ok(self.0.state().programs.clone())
    }

    fn end(&self) -> io::Result<()> {
        let mut state = self.0.state();
        state.ends += 1;
        if state.refuse_to_end {
            return Err(still_running(&state.programs));
        }
        state.programs.clear();
        state.exited = true;
        state.closed = true;
        drop(state);
        self.0.0.changed.notify_all();
        Ok(())
    }

    fn wait(&self) -> io::Result<()> {
        drop(self.0.wait_for(|s| s.exited));
        Ok(())
    }
}

struct Reader(FakePty);

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut state = self
            .0
            .wait_for(|s| !s.output.is_empty() || s.exited || s.closed);
        state.output.read(buf)
    }
}

struct Writer(FakePty);

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.0.wait_for(|s| !s.hold_writes || s.closed);
        if state.closed {
            return Err(closed());
        }
        state.written.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
