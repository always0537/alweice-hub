use std::collections::{BTreeSet, VecDeque};
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::pty::{
    Open, Opened, Program, Pty, ShellInfo, check_size, closed, no_such_shell, still_running,
};
use crate::unix_manage::{cloexec_from_3, login_shell, stat};

const ID: &str = "shell";

const GRACE: Duration = Duration::from_millis(500);
const END_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);
const MAX_KEPT_OUTPUT: usize = 1024 * 1024;

fn shell() -> PathBuf {
    login_shell()
        .ok()
        .filter(|path| path.is_absolute() && path.is_file())
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

fn name_of(shell: &Path) -> &OsStr {
    shell.file_name().unwrap_or(shell.as_os_str())
}

pub(crate) fn shells() -> Vec<ShellInfo> {
    vec![ShellInfo {
        id: ID,
        name: name_of(&shell()).to_string_lossy().into_owned(),
    }]
}

pub(crate) fn open(o: &Open) -> io::Result<Opened> {
    if o.shell != ID {
        return Err(no_such_shell(o.shell));
    }
    let shell = shell();
    let (master, slave) = open_pair()?;
    set_size(master.as_raw_fd(), o.cols, o.rows)?;
    let master = Arc::new(Master::new(master)?);

    // A name that starts with `-` makes it a login shell.
    let mut login = OsString::from("-");
    login.push(name_of(&shell));
    let mut cmd = Command::new(&shell);
    cmd.arg0(login)
        .current_dir(o.cwd)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .envs(o.env.iter().copied())
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // SAFETY: the closure only makes async-signal-safe calls.
    unsafe { cmd.pre_exec(enter_terminal) };
    let child = cmd
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("cannot start {}: {e}", shell.display())))?;
    // The reader sees no end while `cmd` holds copies of the slave.
    drop(cmd);

    let pty = UnixPty {
        shell: Shell::watch(child)?,
        master: master.clone(),
        ending: Mutex::new(()),
    };
    Ok(Opened {
        pty: Arc::new(pty),
        reader: Box::new(Reader(master.clone())),
        writer: Box::new(Writer(master)),
    })
}

fn enter_terminal() -> io::Result<()> {
    // `nohup` and a `&` in a script start programs with some of these ignored, which is inherited.
    for signal in [
        libc::SIGHUP,
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGTERM,
        libc::SIGTSTP,
        libc::SIGTTIN,
        libc::SIGTTOU,
        libc::SIGCHLD,
    ] {
        // SAFETY: plain signal(2) call.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
    // SAFETY: plain setsid(2) and ioctl(2) calls; stdin is the slave.
    if unsafe { libc::setsid() } == -1
        || unsafe { libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY, 0) } == -1
    {
        return Err(io::Error::last_os_error());
    }
    cloexec_from_3();
    Ok(())
}

fn open_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC | libc::O_NONBLOCK;
    // SAFETY: plain posix_openpt(3) call.
    let fd = check(unsafe { libc::posix_openpt(flags) })?;
    // SAFETY: `fd` is new and owned by nothing else.
    let master = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut name = [0 as libc::c_char; 64];
    // SAFETY: `fd` is an open master; the length of `name` is passed.
    unsafe {
        check(libc::grantpt(fd))?;
        check(libc::unlockpt(fd))?;
        match libc::ptsname_r(fd, name.as_mut_ptr(), name.len()) {
            0 => {}
            error => return Err(io::Error::from_raw_os_error(error)),
        }
    }
    // SAFETY: ptsname_r ended the name with a NUL.
    let name = unsafe { CStr::from_ptr(name.as_ptr()) };
    let slave: File = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(OsStr::from_bytes(name.to_bytes()))?;
    Ok((master, slave.into()))
}

fn set_size(master: RawFd, cols: u16, rows: u16) -> io::Result<()> {
    check_size(cols, rows)?;
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: this request reads a `winsize`.
    check(unsafe { libc::ioctl(master, libc::TIOCSWINSZ, &raw const size) }).map(|_| ())
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    match result {
        -1 => Err(io::Error::last_os_error()),
        ok => Ok(ok),
    }
}

/// The kernel hangs up the terminal only when the last fd of its master closes.
struct Master {
    open: Mutex<OpenMaster>,
    closing: OwnedFd,
}

struct OpenMaster {
    fd: Option<File>,
    rest: VecDeque<u8>,
}

impl Master {
    fn new(fd: OwnedFd) -> io::Result<Master> {
        // SAFETY: plain eventfd(2) call; the fd is new and owned by nothing else.
        let closing = unsafe { OwnedFd::from_raw_fd(check(libc::eventfd(0, libc::EFD_CLOEXEC))?) };
        Ok(Master {
            open: Mutex::new(OpenMaster {
                fd: Some(fd.into()),
                rest: VecDeque::new(),
            }),
            closing,
        })
    }

    fn close(&self) {
        let mut open = self.open.lock().unwrap();
        let Some(mut fd) = open.fd.take() else {
            return;
        };
        let mut buf = [0; 4096];
        while open.rest.len() < MAX_KEPT_OUTPUT {
            match fd.read(&mut buf) {
                Ok(n) if n > 0 => open.rest.extend(&buf[..n]),
                _ => break,
            }
        }
        let one = 1u64.to_ne_bytes();
        // SAFETY: an eventfd takes 8 bytes; it is open as long as `self`.
        unsafe { libc::write(self.closing.as_raw_fd(), one.as_ptr().cast(), one.len()) };
    }

    fn wait_for(&self, fd: RawFd, events: libc::c_short) -> io::Result<()> {
        let waiting = |fd, events| libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        // `fd` may be another file by now; then `closing` is readable already.
        let mut fds = [
            waiting(fd, events),
            waiting(self.closing.as_raw_fd(), libc::POLLIN),
        ];
        // SAFETY: the array and its length.
        match check(unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) }) {
            Err(e) if e.kind() != io::ErrorKind::Interrupted => Err(e),
            _ => Ok(()),
        }
    }
}

struct Reader(Arc<Master>);

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let fd = {
                let mut open = self.0.open.lock().unwrap();
                let Some(fd) = &mut open.fd else {
                    return open.rest.read(buf);
                };
                match fd.read(buf) {
                    // What Linux answers once the shell and all its programs have closed the terminal.
                    Err(e) if e.raw_os_error() == Some(libc::EIO) => return Ok(0),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => fd.as_raw_fd(),
                    done => return done,
                }
            };
            self.0.wait_for(fd, libc::POLLIN)?;
        }
    }
}

struct Writer(Arc<Master>);

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            let fd = {
                let mut open = self.0.open.lock().unwrap();
                let fd = open.fd.as_mut().ok_or_else(closed)?;
                match fd.write(buf) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => fd.as_raw_fd(),
                    done => return done,
                }
            };
            self.0.wait_for(fd, libc::POLLOUT)?;
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Once it is reaped, the kernel can give its id, which is also its session's, to another process.
struct Shell {
    pid: u32,
    life: Mutex<Life>,
    changed: Condvar,
}

#[derive(Default)]
struct Life {
    exited: bool,
    released: bool,
}

impl Shell {
    fn watch(child: Child) -> io::Result<Arc<Shell>> {
        let shell = Arc::new(Shell {
            pid: child.id(),
            life: Mutex::default(),
            changed: Condvar::new(),
        });
        let child = Arc::new(Mutex::new(child));
        let (watched, its_child) = (shell.clone(), child.clone());
        let started = std::thread::Builder::new()
            .name("terminal shell".to_string())
            .spawn(move || {
                wait_without_reaping(watched.pid);
                watched.change(|life| life.exited = true);
                drop(watched.when(|life| life.released));
                let _ = its_child.lock().unwrap().wait();
            });
        if let Err(e) = started {
            let mut child = child.lock().unwrap();
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(shell)
    }

    fn change(&self, f: impl FnOnce(&mut Life)) {
        f(&mut self.life.lock().unwrap());
        self.changed.notify_all();
    }

    fn when(&self, ready: impl Fn(&Life) -> bool) -> MutexGuard<'_, Life> {
        let life = self.life.lock().unwrap();
        self.changed.wait_while(life, |life| !ready(life)).unwrap()
    }

    fn release(&self) {
        self.change(|life| life.released = true);
    }

    fn is_released(&self) -> bool {
        self.life.lock().unwrap().released
    }
}

fn wait_without_reaping(pid: u32) {
    loop {
        // SAFETY: a zeroed siginfo_t is valid, and waitid fills it in.
        let waited = check(unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        });
        if !waited.is_err_and(|e| e.kind() == io::ErrorKind::Interrupted) {
            return;
        }
    }
}

struct UnixPty {
    shell: Arc<Shell>,
    master: Arc<Master>,
    ending: Mutex<()>,
}

struct Member {
    program: Program,
    group: libc::pid_t,
}

impl UnixPty {
    fn members(&self) -> io::Result<Vec<Member>> {
        let mut members = Vec::new();
        for entry in fs::read_dir("/proc")? {
            let name = entry?.file_name();
            let Some(pid) = name.to_str().and_then(|name| name.parse().ok()) else {
                continue;
            };
            let Some((name, fields)) = stat(pid) else {
                continue;
            };
            // Fields 3 to 6 of `/proc/<pid>/stat`.
            let [state, _, group, session, ..] = &fields[..] else {
                continue;
            };
            if session.parse() != Ok(self.shell.pid) || state == "Z" || state == "X" {
                continue;
            }
            if let Ok(group) = group.parse() {
                members.push(Member {
                    program: Program { pid, name },
                    group,
                });
            }
        }
        Ok(members)
    }
}

fn signal(members: &[Member], signals: &[libc::c_int]) {
    let groups: BTreeSet<libc::pid_t> = members.iter().map(|m| m.group).collect();
    // kill(-1) goes to every process of the user.
    for group in groups.into_iter().filter(|&group| group > 1) {
        for &signal in signals {
            // SAFETY: plain kill(2) on a process group.
            unsafe { libc::kill(-group, signal) };
        }
    }
}

impl Drop for UnixPty {
    fn drop(&mut self) {
        self.master.close();
        self.shell.release();
    }
}

impl Pty for UnixPty {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let open = self.master.open.lock().unwrap();
        let fd = open.fd.as_ref().ok_or_else(closed)?;
        set_size(fd.as_raw_fd(), cols, rows)
    }

    fn programs(&self) -> io::Result<Vec<Program>> {
        if self.shell.is_released() {
            return Ok(Vec::new());
        }
        let members = self.members()?.into_iter().map(|m| m.program);
        Ok(members.filter(|p| p.pid != self.shell.pid).collect())
    }

    fn end(&self) -> io::Result<()> {
        let _one_at_a_time = self.ending.lock().unwrap();
        if self.shell.is_released() {
            return Ok(());
        }
        let start = Instant::now();
        // A stopped program gets the hangup only once it goes on.
        signal(&self.members()?, &[libc::SIGHUP, libc::SIGCONT]);
        loop {
            let left = self.members()?;
            let waited = start.elapsed();
            if left.is_empty() {
                self.master.close();
                self.shell.release();
                return Ok(());
            }
            if waited >= END_TIMEOUT {
                let left: Vec<Program> = left.into_iter().map(|m| m.program).collect();
                return Err(still_running(&left));
            }
            if waited >= GRACE {
                signal(&left, &[libc::SIGKILL]);
                self.master.close();
            }
            std::thread::sleep(POLL);
        }
    }

    fn wait(&self) -> io::Result<()> {
        drop(self.shell.when(|life| life.exited));
        Ok(())
    }
}
