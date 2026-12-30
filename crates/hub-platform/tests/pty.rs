//! Real shells in terminals of their own (`hub_platform::pty::Os`).
//!
//! Some tests need another process: a Hub in the background, a Hub that is killed, a window
//! program, a program run in the terminal. The test executable is that process: run again with
//! `HUB_TEST_HELPER` set and the name of a `helper_...` test as the filter, it does its part and
//! puts what it found in the file `HUB_TEST_OUT` names. Without the variable the helpers return
//! at once.
//!
//! What a test looks for never stands in the line it types, as the terminal shows that line too.
//! Every program started here ends by itself after two minutes at most.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use hub_platform::pty::{Open, Os, Program, Pty, PtyHost};

const HELPER_ENV: &str = "HUB_TEST_HELPER";
const OUT_ENV: &str = "HUB_TEST_OUT";
/// The process id of the "Hub", for the helper that runs in the terminal.
const HUB_ENV: &str = "HUB_TEST_HUB";

/// How long something that happens soon may take on a busy machine.
const SOON: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(50);

/// What differs per OS in the tests both have.
#[cfg(windows)]
mod os {
    use super::*;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    /// The shell of the tests that need only one: it has no settings of the user.
    pub const SHELL: &str = "cmd";
    pub const PROGRAM: &str = "PING.EXE";
    /// What the programs of [`foreground`] and [`BACKGROUND_THAT_PRINTS`] print, in every language of Windows.
    pub const PRINTS: &str = "TTL=";

    /// For [`SHELL`]; what it prints goes to the terminal.
    pub const BACKGROUND_THAT_PRINTS: &str = "start /b ping -n 119 127.0.0.1";

    /// A program that runs for two minutes.
    pub fn foreground(_shell: &str) -> String {
        "ping -n 120 127.0.0.1".to_string()
    }

    pub fn background(shell: &str) -> String {
        match shell {
            "cmd" => "start /b ping -n 119 127.0.0.1 >nul",
            "powershell" => {
                "Start-Process -NoNewWindow ping -ArgumentList '-n 119 127.0.0.1' \
                 -RedirectStandardOutput ping.txt"
            }
            _ => "ping -n 119 127.0.0.1 >/dev/null &",
        }
        .to_string()
    }

    /// Prints `text` (letters only).
    pub fn print(shell: &str, text: &str) -> String {
        let (a, b) = text.split_at(1);
        match shell {
            "cmd" => format!("echo {a}^{b}"),
            "powershell" => format!("'{a}'+'{b}'"),
            _ => format!("echo {a}''{b}"),
        }
    }

    /// Prints the current folder and `$HUB_PTY_VALUE`, each in brackets.
    pub fn print_place(shell: &str) -> &'static str {
        match shell {
            "cmd" => "echo [%CD%][%HUB_PTY_VALUE%]",
            "powershell" => "\"[$((Get-Location).Path)][$env:HUB_PTY_VALUE]\"",
            _ => "echo \"[$(cygpath -w \"$PWD\")][$HUB_PTY_VALUE]\"",
        }
    }

    /// Prints the size of the terminal as [`size`] writes it, and the shell that can.
    pub const SIZE_SHELL: &str = "powershell";
    pub const PRINT_SIZE: &str =
        "\"[$($Host.UI.RawUI.WindowSize.Width)x$($Host.UI.RawUI.WindowSize.Height)]\"";

    pub fn size(cols: u16, rows: u16) -> String {
        format!("[{cols}x{rows}]")
    }

    /// The line that runs `exe`.
    pub fn run(shell: &str, exe: &Path, args: &[&str]) -> String {
        let (exe, args) = (exe.display(), args.join(" "));
        match shell {
            "cmd" => format!("\"{exe}\" {args}"),
            "powershell" => format!("& '{exe}' {args}"),
            _ => format!("'{exe}' {args}"),
        }
    }

    /// The shells `alweice-hub` may be run in with a difference.
    pub const SHELLS_TO_UPDATE_IN: &[&str] = &["powershell", "git-bash"];

    /// A program that runs for two minutes, for `spawn_beside`.
    pub fn sleeper() -> (PathBuf, Vec<OsString>) {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let args = ["-n", "118", "127.0.0.1"].map(OsString::from);
        (system.join("PING.EXE"), args.to_vec())
    }

    pub fn children_of(parent: u32) -> Vec<u32> {
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut children = Vec::new();
        // SAFETY: `entry` has its size set, as these calls require; the snapshot is closed once.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                if entry.th32ParentProcessID == parent {
                    children.push(entry.th32ProcessID);
                }
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            CloseHandle(snapshot).unwrap();
        }
        children
    }
}

#[cfg(unix)]
mod os {
    use super::*;

    pub const SHELL: &str = "shell";
    pub const PROGRAM: &str = "sleep";
    /// What [`foreground`] and [`BACKGROUND_THAT_PRINTS`] print.
    pub const PRINTS: &str = "running";

    /// A program that runs for two minutes.
    pub fn foreground(_shell: &str) -> String {
        "echo run''ning; sleep 120".to_string()
    }

    pub fn background(_shell: &str) -> String {
        "sleep 119 &".to_string()
    }

    pub const BACKGROUND_THAT_PRINTS: &str = "(echo run''ning; exec sleep 119) &";

    /// Prints `text` (letters only).
    pub fn print(_shell: &str, text: &str) -> String {
        let (a, b) = text.split_at(1);
        format!("echo {a}''{b}")
    }

    /// Prints the current folder and `$HUB_PTY_VALUE`, each in brackets.
    pub fn print_place(_shell: &str) -> &'static str {
        "echo \"[$PWD][$HUB_PTY_VALUE]\""
    }

    /// Prints the size of the terminal as [`size`] writes it, and the shell that can.
    pub const SIZE_SHELL: &str = SHELL;
    pub const PRINT_SIZE: &str = "echo \"[$(stty size)]\"";

    pub fn size(cols: u16, rows: u16) -> String {
        format!("[{rows} {cols}]")
    }

    /// The line that runs `exe`.
    pub fn run(_shell: &str, exe: &Path, args: &[&str]) -> String {
        format!("'{}' {}", exe.display(), args.join(" "))
    }

    pub const SHELLS_TO_UPDATE_IN: &[&str] = &[SHELL];

    /// A program that runs for two minutes, for `spawn_beside`.
    pub fn sleeper() -> (PathBuf, Vec<OsString>) {
        (PathBuf::from("sleep"), vec![OsString::from("118")])
    }

    pub fn children_of(parent: u32) -> Vec<u32> {
        let parent = parent.to_string();
        let is_child = |pid: &u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let after_name = stat.rsplit(')').next().unwrap_or_default();
            after_name.split_whitespace().nth(1) == Some(&parent)
        };
        std::fs::read_dir("/proc")
            .unwrap()
            .filter_map(|entry| entry.unwrap().file_name().to_str()?.parse().ok())
            .filter(is_child)
            .collect()
    }
}

/// A folder of the test, as shells print it: no `\\?\`, no short names, no links.
struct Folder {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

fn folder() -> Folder {
    let dir = tempfile::tempdir().unwrap();
    let whole = dir.path().canonicalize().unwrap();
    let path = match whole.to_str().unwrap().strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => whole,
    };
    Folder { _dir: dir, path }
}

fn is_alive(pid: u32) -> bool {
    hub_platform::native().is_alive(pid)
}

/// Asks until `f` has an answer.
fn until<T>(what: &str, within: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + within;
    loop {
        if let Some(found) = f() {
            return found;
        }
        assert!(Instant::now() < deadline, "not within {within:?}: {what}");
        std::thread::sleep(POLL);
    }
}

fn wait_gone(pids: &[u32], within: Duration) {
    until(&format!("{pids:?} end"), within, || {
        (!pids.iter().any(|&pid| is_alive(pid))).then_some(())
    });
}

/// What the terminal printed so far, and whether the reader came to its end.
#[derive(Default)]
struct Printed {
    state: Mutex<(Vec<u8>, bool)>,
    changed: Condvar,
}

/// An open shell, ended when dropped, also when the test fails.
struct Term {
    shell: String,
    pty: Arc<dyn Pty>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    printed: Arc<Printed>,
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.pty.end();
    }
}

impl Term {
    /// Wide enough that no line the tests look for is broken.
    fn open(shell: &str, cwd: &Path, env: &[(&str, &OsStr)]) -> Term {
        Term::open_sized(shell, cwd, env, (400, 40))
    }

    fn open_sized(shell: &str, cwd: &Path, env: &[(&str, &OsStr)], size: (u16, u16)) -> Term {
        let opened = Os
            .open(&Open {
                shell,
                cwd,
                cols: size.0,
                rows: size.1,
                env,
            })
            .unwrap();
        let term = Term {
            shell: shell.to_string(),
            pty: opened.pty,
            writer: Arc::new(Mutex::new(opened.writer)),
            printed: Arc::default(),
        };
        let (printed, writer) = (term.printed.clone(), term.writer.clone());
        let mut reader = opened.reader;
        std::thread::spawn(move || {
            let mut buf = [0; 4096];
            let mut asked = 0;
            loop {
                let n = reader.read(&mut buf).unwrap();
                let mut state = printed.state.lock().unwrap();
                state.0.extend_from_slice(&buf[..n]);
                state.1 = n == 0;
                // Windows asks what the terminal can do and waits seconds for the answer.
                let asks = count(&state.0, b"\x1b[c");
                drop(state);
                printed.changed.notify_all();
                if n == 0 {
                    return;
                }
                if asks > asked {
                    asked = asks;
                    let _ = writer.lock().unwrap().write_all(b"\x1b[?6c");
                }
            }
        });
        term
    }

    fn send(&self, bytes: &[u8]) {
        self.writer.lock().unwrap().write_all(bytes).unwrap();
    }

    fn enter(&self, line: &str) {
        self.send(format!("{line}\r").as_bytes());
    }

    fn shows(&self, text: &str, within: Duration) -> bool {
        let state = self.printed.state.lock().unwrap();
        let (_state, waited) = self
            .printed
            .changed
            .wait_timeout_while(state, within, |s| !plain(&s.0).contains(text))
            .unwrap();
        !waited.timed_out()
    }

    /// Enters `line` until the terminal shows `text`: again when it does not, as a shell that
    /// is just starting may throw away what was typed, or answer before a change got to it.
    fn enter_until(&self, line: &str, text: &str) {
        for _ in 0..6 {
            self.enter(line);
            if self.shows(text, SOON / 6) {
                return;
            }
        }
        panic!(
            "{}: no {text:?} after {line:?} in {:?}",
            self.shell,
            plain(&self.printed.state.lock().unwrap().0)
        );
    }

    /// Waits until the shell takes commands; `mark` must be new for this terminal.
    fn takes_commands(&self, mark: &str) {
        self.enter_until(&os::print(&self.shell, mark), mark);
    }

    fn programs_when(&self, what: &str, ready: impl Fn(&[Program]) -> bool) -> Vec<Program> {
        let deadline = Instant::now() + SOON;
        loop {
            let programs = self.pty.programs().unwrap();
            if ready(&programs) {
                return programs;
            }
            let shell = &self.shell;
            assert!(Instant::now() < deadline, "{shell}: {what}: {programs:?}");
            std::thread::sleep(POLL);
        }
    }

    /// Waits until `n` programs are open, all [`os::PROGRAM`]; their process ids.
    fn pids_when(&self, n: usize) -> Vec<u32> {
        let open = |p: &[Program]| {
            p.len() == n && p.iter().all(|p| p.name.eq_ignore_ascii_case(os::PROGRAM))
        };
        self.programs_when(&format!("{n} programs are open"), open)
            .iter()
            .map(|p| p.pid)
            .collect()
    }

    fn has_ended(&self) -> bool {
        let state = self.printed.state.lock().unwrap();
        let waited = self
            .printed
            .changed
            .wait_timeout_while(state, SOON, |s| !s.1)
            .unwrap()
            .1;
        !waited.timed_out()
    }
}

fn count(bytes: &[u8], part: &[u8]) -> usize {
    bytes.windows(part.len()).filter(|w| *w == part).count()
}

/// The text of terminal output, without its control sequences.
fn plain(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut chars = text.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                chars.by_ref().find(|c| ('@'..='~').contains(c));
            }
            Some(']') => while chars.next_if(|&c| c != '\x07' && c != '\x1b').is_some() {},
            _ => {}
        }
    }
    out
}

fn is_helper() -> bool {
    std::env::var_os(HELPER_ENV).is_some()
}

/// The command that runs the helper test `name`, which writes to `out`.
fn helper(name: &str, out: &Path) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(helper_args(name))
        .env(HELPER_ENV, "1")
        .env(OUT_ENV, out)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    cmd
}

fn helper_args(name: &str) -> [&str; 3] {
    [name, "--exact", "--test-threads=1"]
}

/// Writes the file `HUB_TEST_OUT` names, all of it at once.
fn report(text: &str) {
    let out = PathBuf::from(std::env::var_os(OUT_ENV).unwrap());
    let part = out.with_extension("part");
    std::fs::write(&part, text).unwrap();
    std::fs::rename(part, out).unwrap();
}

fn reported(out: &Path) -> String {
    until(&format!("{}", out.display()), SOON * 2, || {
        std::fs::read_to_string(out).ok()
    })
}

fn pids(text: &str) -> Vec<u32> {
    text.split_whitespace()
        .map(|pid| pid.parse().unwrap())
        .collect()
}

#[test]
fn shells_are_the_ones_of_this_machine() {
    let shells: Vec<(&str, String)> = Os.shells().into_iter().map(|s| (s.id, s.name)).collect();
    #[cfg(windows)]
    {
        let named = |id, name: &str| (id, name.to_string());
        let mut want = vec![named("powershell", "PowerShell"), named("cmd", "cmd")];
        let git = hub_platform::find_executable("git", std::env::var_os("PATH").as_deref());
        if git.is_some() {
            want.push(named("git-bash", "Git Bash"));
        }
        assert_eq!(shells, want);
    }
    #[cfg(unix)]
    {
        let me = Command::new("id").arg("-u").output().unwrap().stdout;
        let me = String::from_utf8(me).unwrap();
        let users = std::fs::read_to_string("/etc/passwd").unwrap();
        let shell = users
            .lines()
            .map(|user| user.split(':').collect::<Vec<_>>())
            .find(|user| user[2] == me.trim())
            .map(|user| user[6].rsplit('/').next().unwrap().to_string());
        assert_eq!(shells, [("shell", shell.unwrap())]);
    }
}

#[test]
fn each_shell_opens_in_the_folder() {
    let dir = folder();
    let cwd = dir.path.join("資料夾");
    std::fs::create_dir(&cwd).unwrap();
    for shell in Os.shells() {
        let term = Term::open(shell.id, &cwd, &[("HUB_PTY_VALUE", OsStr::new("中文"))]);
        term.enter_until(
            os::print_place(shell.id),
            &format!("[{}][中文]", cwd.display()),
        );
        term.pty.end().unwrap();
    }
}

#[test]
fn a_shell_that_cannot_open_is_an_error() {
    let dir = folder();
    let out = dir.path.join("out");
    let status = helper("helper_cannot_open", &out).status().unwrap();
    assert!(status.success());
    assert_eq!(reported(&out), "no process left");
}

/// In a process of its own, so that every child it has is one of these shells.
#[test]
fn helper_cannot_open() {
    if !is_helper() {
        return;
    }
    let dir = folder();
    let file = dir.path.join("file");
    std::fs::write(&file, "").unwrap();
    let before = os::children_of(std::process::id());
    let error = |shell: &str, cwd: &Path, cols: u16, env: &[(&str, &OsStr)]| {
        let open = Open {
            shell,
            cwd,
            cols,
            rows: 24,
            env,
        };
        Os.open(&open).map(|_| ()).unwrap_err().kind()
    };
    use std::io::ErrorKind::{InvalidInput, NotADirectory, NotFound};
    let missing = dir.path.join("missing");
    assert_eq!(error(os::SHELL, &missing, 80, &[]), NotFound);
    assert_eq!(error(os::SHELL, &file, 80, &[]), NotADirectory);
    assert_eq!(error("no-such-shell", &dir.path, 80, &[]), NotFound);
    assert_eq!(error(os::SHELL, &dir.path, 0, &[]), InvalidInput);
    let broken = [("HUB_PTY_VALUE", OsStr::new("a\0b"))];
    assert_eq!(error(os::SHELL, &dir.path, 80, &broken), InvalidInput);
    assert_eq!(os::children_of(std::process::id()), before);
    report("no process left");
}

#[test]
fn the_shell_sees_a_new_size() {
    let dir = folder();
    let term = Term::open_sized(os::SIZE_SHELL, &dir.path, &[], (80, 24));
    term.enter_until(os::PRINT_SIZE, &os::size(80, 24));
    term.pty.resize(100, 30).unwrap();
    term.enter_until(os::PRINT_SIZE, &os::size(100, 30));
    assert!(term.pty.resize(0, 30).is_err());
}

#[test]
fn ctrl_c_stops_the_program_of_a_background_hub() {
    let dir = folder();
    let out = dir.path.join("out");
    let status = helper("helper_start_background_hub", &out)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(reported(&out), "stopped in every shell");
}

/// Starts `helper_background_hub` as the Hub starts in the background.
#[test]
fn helper_start_background_hub() {
    if !is_helper() {
        return;
    }
    let args = helper_args("helper_background_hub").map(OsString::from);
    let exe = std::env::current_exe().unwrap();
    hub_platform::native()
        .spawn_detached(&exe, &args, &std::env::temp_dir(), &[])
        .unwrap();
}

#[test]
fn helper_background_hub() {
    if !is_helper() {
        return;
    }
    let stop_one_in_each = || {
        let dir = folder();
        for shell in Os.shells() {
            let term = Term::open(shell.id, &dir.path, &[]);
            term.takes_commands("before");
            term.enter(&os::foreground(shell.id));
            let pids = term.pids_when(1);
            // Not before the program runs: until then the shell takes the key.
            assert!(term.shows(os::PRINTS, SOON), "{}", shell.id);
            term.send(b"\x03");
            until(
                &format!("Ctrl+C stops {pids:?} in {}", shell.id),
                Duration::from_secs(10),
                || (!is_alive(pids[0])).then_some(()),
            );
            term.takes_commands("after");
        }
    };
    // Nobody sees this process fail, so what went wrong is in the report.
    match std::panic::catch_unwind(stop_one_in_each) {
        Ok(()) => report("stopped in every shell"),
        Err(e) => report(e.downcast_ref::<String>().map_or("failed", |text| text)),
    }
}

#[test]
fn programs_are_what_the_shell_started() {
    let dir = folder();
    for shell in Os.shells() {
        let term = Term::open(shell.id, &dir.path, &[]);
        term.takes_commands("ready");
        term.programs_when("nothing is open", |p| p.is_empty());

        term.enter(&os::background(shell.id));
        let background = term.pids_when(1);
        term.enter(&os::foreground(shell.id));
        let both = term.pids_when(2);
        assert!(both.contains(&background[0]), "{both:?} {background:?}");
        assert!(both.iter().all(|&pid| is_alive(pid)));
    }
}

/// This executable with the subsystem of a window program, which makes it one.
#[cfg(windows)]
fn window_exe(dir: &Path) -> PathBuf {
    let exe = dir.join("window.exe");
    let mut bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let header = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    let subsystem = &mut bytes[header + 0x5C..header + 0x5E];
    assert_eq!(subsystem, [3, 0], "a console program");
    subsystem.copy_from_slice(&[2, 0]);
    std::fs::write(&exe, bytes).unwrap();
    exe
}

#[cfg(windows)]
#[test]
fn window_programs_and_theirs_are_left_alone() {
    let dir = folder();
    let out = dir.path.join("out");
    let exe = window_exe(&dir.path);

    let env = [(HELPER_ENV, OsStr::new("1")), (OUT_ENV, out.as_os_str())];
    let term = Term::open("cmd", &dir.path, &env);
    term.takes_commands("ready");
    term.enter(&os::run("cmd", &exe, &helper_args("helper_window_program")));
    let window = pids(&reported(&out));
    let [_, child] = window[..] else {
        panic!("{window:?}")
    };
    term.enter(&os::background("cmd"));
    let background = term.pids_when(1);
    assert_ne!(background, [child]);

    let ended = term.pty.end();
    let left: Vec<bool> = window.iter().map(|&pid| is_alive(pid)).collect();
    for &pid in &window {
        hub_platform::native().terminate(pid).unwrap();
    }
    ended.unwrap();
    assert_eq!(left, [true, true], "the window program and its child");
    assert!(!is_alive(background[0]));
    // Its executable cannot be deleted before that.
    wait_gone(&window, SOON);
}

/// Starts a console program without a window, reports both process ids and stays.
#[cfg(windows)]
#[test]
fn helper_window_program() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if !is_helper() {
        return;
    }
    let (exe, args) = os::sleeper();
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .unwrap();
    report(&format!("{} {}", std::process::id(), child.id()));
    child.wait().unwrap();
}

#[test]
fn ending_ends_what_the_shell_started() {
    let dir = folder();
    let term = Term::open(os::SHELL, &dir.path, &[]);
    term.takes_commands("ready");
    term.enter(&os::background(os::SHELL));
    term.pids_when(1);
    term.enter(&os::foreground(os::SHELL));
    let pids = term.pids_when(2);

    let start = Instant::now();
    term.pty.end().unwrap();
    assert!(start.elapsed() < Duration::from_secs(3));
    assert!(!pids.iter().any(|&pid| is_alive(pid)));
    term.pty.wait().unwrap();
    assert!(term.pty.programs().unwrap().is_empty());

    term.pty.end().unwrap();
    assert!(term.has_ended());
    assert!(term.writer.lock().unwrap().write(b"x").is_err());
    assert!(term.pty.resize(80, 24).is_err());
}

#[test]
fn waiting_ends_with_the_shell() {
    let dir = folder();
    let term = Term::open(os::SHELL, &dir.path, &[]);
    term.takes_commands("ready");
    let (tx, rx) = mpsc::channel();
    for _ in 0..2 {
        let (pty, tx) = (term.pty.clone(), tx.clone());
        std::thread::spawn(move || tx.send(pty.wait().is_ok()));
    }
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    term.enter("exit");
    assert!(rx.recv_timeout(SOON).unwrap());
    assert!(rx.recv_timeout(SOON).unwrap());
    term.pty.wait().unwrap();
}

#[test]
fn a_killed_hub_leaves_no_program() {
    let dir = folder();
    let out = dir.path.join("out");
    let mut hub = helper("helper_hub_to_kill", &out).spawn().unwrap();
    let mut pids = pids(&reported(&out));
    pids.extend(os::children_of(hub.id()));
    assert!(pids.len() >= 2, "a program and the shell: {pids:?}");
    assert!(pids.iter().all(|&pid| is_alive(pid)));
    hub.kill().unwrap();
    hub.wait().unwrap();
    wait_gone(&pids, Duration::from_secs(10));
}

#[test]
fn helper_hub_to_kill() {
    if !is_helper() {
        return;
    }
    let dir = std::env::temp_dir();
    let term = Term::open(os::SHELL, &dir, &[]);
    term.takes_commands("ready");
    term.enter(os::BACKGROUND_THAT_PRINTS);
    // One that is only just starting may not be attached to the terminal yet, and stay.
    assert!(term.shows(os::PRINTS, SOON));
    report(&term.pids_when(1)[0].to_string());
    std::thread::sleep(SOON * 2);
}

#[test]
fn a_program_beside_the_hub_outlives_the_terminal() {
    let dir = folder();
    let hub = OsString::from(std::process::id().to_string());
    let have = Os.shells();
    for shell in os::SHELLS_TO_UPDATE_IN {
        if !have.iter().any(|s| s.id == *shell) {
            println!("skipped: no {shell} on this machine");
            continue;
        }
        let out = dir.path.join(shell);
        let env = [
            (HELPER_ENV, OsStr::new("1")),
            (OUT_ENV, out.as_os_str()),
            (HUB_ENV, hub.as_os_str()),
        ];
        let term = Term::open(shell, &dir.path, &env);
        term.takes_commands("ready");
        let exe = std::env::current_exe().unwrap();
        term.enter(&os::run(shell, &exe, &helper_args("helper_beside")));
        let beside = pids(&reported(&out))[0];
        let programs = term.pty.programs().unwrap();
        let ended = term.pty.end();
        let outlived = is_alive(beside);
        hub_platform::native().terminate(beside).unwrap();
        ended.unwrap();
        assert!(outlived, "{shell}");
        assert!(!programs.iter().any(|p| p.pid == beside), "{programs:?}");
    }
}

#[test]
fn helper_beside() {
    if !is_helper() {
        return;
    }
    let hub = std::env::var(HUB_ENV).unwrap().parse().unwrap();
    let (exe, args) = os::sleeper();
    let pid = hub_platform::native()
        .spawn_beside(hub, &exe, &args, &std::env::temp_dir(), &[])
        .unwrap();
    report(&pid.to_string());
}

#[cfg(windows)]
#[test]
fn nothing_starts_beside_a_process_that_is_gone() {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(helper_args("helper_beside"))
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    // `child` keeps its handle, so the id is not given to another process.
    child.wait().unwrap();
    let (exe, args) = os::sleeper();
    let before = os::children_of(child.id());
    hub_platform::native()
        .spawn_beside(child.id(), &exe, &args, &std::env::temp_dir(), &[])
        .unwrap_err();
    assert_eq!(os::children_of(child.id()), before);
}

/// Opens the window program of this file from `term`, a bash; its process id and its child's.
#[cfg(windows)]
fn open_window_program(term: &Term, dir: &Path, out: &Path) -> Vec<u32> {
    let run = os::run(
        "git-bash",
        &window_exe(dir),
        &helper_args("helper_window_program"),
    );
    term.enter(&format!("{run} &"));
    pids(&reported(out))
}

#[cfg(windows)]
#[test]
fn git_bash_hides_nothing_it_started() {
    if !Os.shells().iter().any(|s| s.id == "git-bash") {
        println!("skipped: no Git Bash on this machine");
        return;
    }
    let dir = folder();
    let out = dir.path.join("out");
    let env = [(HELPER_ENV, OsStr::new("1")), (OUT_ENV, out.as_os_str())];
    let term = Term::open("git-bash", &dir.path, &env);
    term.takes_commands("ready");

    let window = open_window_program(&term, &dir.path, &out);
    let listed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        term.pids_when(0);
        term.enter(&os::background("git-bash"));
        let mut listed = term.pids_when(1);
        term.enter(
            "powershell -NoProfile -Command \"Start-Process -WindowStyle Hidden ping \
             -ArgumentList '-n 117 127.0.0.1'\"",
        );
        listed.extend(term.pids_when(2));
        listed
    }));
    let ended = term.pty.end();
    let left: Vec<bool> = window.iter().map(|&pid| is_alive(pid)).collect();
    for &pid in &window {
        hub_platform::native().terminate(pid).unwrap();
    }
    let listed = listed.unwrap();
    ended.unwrap();
    assert_eq!(left, [true, true], "the window program and its child");
    assert!(!listed.iter().any(|&pid| is_alive(pid)));
    wait_gone(&window, SOON);
}

#[cfg(windows)]
#[test]
fn a_shell_inside_the_shell_counts() {
    let git = hub_platform::find_executable("git", std::env::var_os("PATH").as_deref());
    let bash = git.iter().flat_map(|git| git.ancestors().skip(1));
    let bash = bash
        .map(|dir| dir.join(r"usr\bin\bash.exe"))
        .find(|bash| bash.is_file());
    let Some(bash) = bash else {
        println!("skipped: no Git Bash on this machine");
        return;
    };
    let dir = folder();
    let out = dir.path.join("out");
    let env = [(HELPER_ENV, OsStr::new("1")), (OUT_ENV, out.as_os_str())];
    let mut term = Term::open("powershell", &dir.path, &env);
    term.takes_commands("ready");
    term.enter(&os::run("powershell", &bash, &["--norc", "-i"]));
    term.shell = "git-bash".to_string();
    term.takes_commands("inside");
    let only_bash = |p: &[Program]| p.len() == 1 && p[0].name.eq_ignore_ascii_case("bash.exe");
    let inner = term.programs_when("the inner bash is open", only_bash);

    let window = open_window_program(&term, &dir.path, &out);
    let after = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        term.programs_when("the inner bash is still open", only_bash)
    }));
    let ended = term.pty.end();
    for &pid in &window {
        hub_platform::native().terminate(pid).unwrap();
    }
    assert_eq!(after.unwrap(), inner);
    ended.unwrap();
    wait_gone(&window, SOON);
}

#[cfg(unix)]
#[test]
fn a_program_that_ignores_hangups_is_killed() {
    let dir = folder();
    let term = Term::open(os::SHELL, &dir.path, &[]);
    term.takes_commands("ready");
    term.enter("(trap '' HUP; exec sleep 119)");
    let pids = term.pids_when(1);
    let start = Instant::now();
    term.pty.end().unwrap();
    let took = start.elapsed();
    assert!(!is_alive(pids[0]));
    assert!(took >= Duration::from_millis(500), "{took:?}");
    assert!(took < Duration::from_secs(3), "{took:?}");
}

#[cfg(unix)]
#[test]
fn a_program_of_another_user_ends_with_the_terminal() {
    let may = Command::new("sudo")
        .args(["-n", "true"])
        .stderr(Stdio::null())
        .status();
    if !may.as_ref().is_ok_and(|status| status.success()) {
        // Where it must run, so that a pass there means it did.
        assert!(std::env::var_os("GITHUB_ACTIONS").is_none(), "{may:?}");
        println!("skipped: no sudo without a password here ({may:?})");
        return;
    }
    let dir = folder();
    let term = Term::open(os::SHELL, &dir.path, &[]);
    term.takes_commands("ready");
    term.enter("sudo -n sleep 119");
    let sudo = term.programs_when("sudo runs", |p| p.iter().any(|p| p.name == "sudo"))[0].pid;
    // sudo may start the program through another sudo, in a terminal of its own.
    let mut all = vec![sudo];
    until("sudo starts the program", SOON, || {
        all.truncate(1);
        let mut next = 0;
        while next < all.len() {
            all.extend(os::children_of(all[next]));
            next += 1;
        }
        let last = std::fs::read_to_string(format!("/proc/{}/comm", all[all.len() - 1]));
        last.is_ok_and(|name| name.trim() == "sleep").then_some(())
    });
    let start = Instant::now();
    term.pty.end().unwrap();
    wait_gone(&all, Duration::from_secs(3).saturating_sub(start.elapsed()));
}

#[cfg(unix)]
#[test]
fn a_program_that_left_the_session_stays() {
    let dir = folder();
    let term = Term::open(os::SHELL, &dir.path, &[]);
    term.takes_commands("ready");
    term.enter("setsid sh -c 'echo $$ >part; mv part pid; exec sleep 119' &");
    let left = pids(&reported(&dir.path.join("pid")))[0];
    term.pids_when(0);
    let ended = term.pty.end();
    // Also while that program still holds its end of the terminal.
    let reader_ended = term.has_ended();
    let stayed = is_alive(left);
    hub_platform::native().terminate(left).unwrap();
    ended.unwrap();
    assert!(stayed);
    assert!(reader_ended);
}
