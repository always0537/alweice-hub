//! Linux implementation.

use std::ffi::{CStr, OsStr};
use std::future::Future;
use std::io::{self, Read};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

use crate::common::{connect_std, find_in_dirs, port_from_argv, trimmed_dir};
use crate::{
    Autostart, AutostartItem, AutostartState, Linger, Net, PathEnv, Paths, Platform, PlatformError,
    Processes, Result, Session, Signals, procs,
};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// How long to wait for the rest of the output once the command has exited.
const OUTPUT_GRACE: Duration = Duration::from_secs(1);

fn failed(what: &str, e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Failed(format!("{what}: {e}"))
}

/// Runs a program directly (no shell) and waits up to 5 s; on timeout it is killed and `None`
/// is returned.
fn run_with_timeout(program: &str, args: &[&str]) -> Option<Output> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    // The reader thread is left behind if a grandchild keeps the pipe open past the deadline.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let stdout = rx.recv_timeout(OUTPUT_GRACE).ok()?;
    Some(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

fn systemctl(args: &[&str]) -> bool {
    let mut full = vec!["--user"];
    full.extend_from_slice(args);
    run_with_timeout("systemctl", &full).is_some_and(|o| o.status.success())
}

/// systemd expands `%` specifiers and `$` variables in ExecStart, even inside quotes.
fn quote_exec(arg: &str) -> String {
    let escaped = arg
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

/// An empty argv would write `ExecStart=`, which clears the command. A unit file cannot hold
/// control characters (a newline would end the ExecStart line), and
/// systemd.service(5) does not say whether `$$` is unescaped in the program path, so a `$`
/// there is refused rather than risked.
fn fits_unit(argv: &[String]) -> bool {
    !argv.is_empty()
        && argv.iter().all(|a| !a.chars().any(char::is_control))
        && argv.first().is_none_or(|exe| !exe.contains('$'))
}

pub fn format_unit(argv: &[String]) -> String {
    let exec = argv
        .iter()
        .map(|a| quote_exec(a))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "[Unit]\nDescription=Alweice Hub\n\n[Service]\nExecStart={exec}\nRestart=no\n\n[Install]\nWantedBy=default.target\n"
    )
}

/// The quoted arguments of a unit's ExecStart line, unescaped, plus the port of a trailing
/// `--port <n>`.
pub fn parse_unit(text: &str) -> Option<(Vec<String>, u16)> {
    let line = text.lines().find_map(|l| l.strip_prefix("ExecStart="))?;
    let mut argv = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut arg = String::new();
        loop {
            match chars.next()? {
                '"' => break,
                '\\' => arg.push(chars.next()?),
                c @ ('%' | '$') => {
                    if chars.peek() == Some(&c) {
                        chars.next();
                    }
                    arg.push(c);
                }
                c => arg.push(c),
            }
        }
        argv.push(arg);
    }
    if argv.is_empty() {
        return None;
    }
    let port = port_from_argv(&argv);
    Some((argv, port))
}

/// Autostart through a systemd user unit.
pub struct SystemdAutostart {
    /// The XDG config base (`$XDG_CONFIG_HOME` or `~/.config`); `None` when neither is known.
    config_dir: Option<PathBuf>,
    unit_name: String,
}

impl SystemdAutostart {
    /// `unit_name` includes `.service`.
    pub fn new(config_dir: PathBuf, unit_name: impl Into<String>) -> SystemdAutostart {
        SystemdAutostart {
            config_dir: Some(config_dir),
            unit_name: unit_name.into(),
        }
    }

    fn unit_path(&self) -> Result<PathBuf> {
        let base = self.config_dir.as_ref().ok_or_else(|| {
            PlatformError::Failed("neither XDG_CONFIG_HOME nor HOME is set".to_string())
        })?;
        Ok(base.join("systemd").join("user").join(&self.unit_name))
    }

    fn available(&self) -> bool {
        systemctl(&["show-environment"])
    }
}

impl Autostart for SystemdAutostart {
    fn query(&self, item: AutostartItem) -> Result<AutostartState> {
        if item == AutostartItem::Desktop {
            return Ok(AutostartState::NotRegistered);
        }
        if !self.available() {
            return Ok(AutostartState::Unavailable);
        }
        let path = self.unit_path()?;
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(AutostartState::NotRegistered);
            }
            Err(e) => return Err(PlatformError::Io(e)),
        };
        if !systemctl(&["is-enabled", &self.unit_name]) {
            return Ok(AutostartState::NotRegistered);
        }
        let (argv, port) =
            parse_unit(&text).ok_or_else(|| failed("cannot read ExecStart", path.display()))?;
        Ok(AutostartState::Registered { argv, port })
    }

    fn register(&self, item: AutostartItem, argv: &[String]) -> Result<()> {
        if item == AutostartItem::Desktop || !self.available() {
            return Err(PlatformError::Unsupported);
        }
        if !fits_unit(argv) {
            return Err(failed("cannot store in a unit file", argv.join(" ")));
        }
        let path = self.unit_path()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let previous = std::fs::read_to_string(&path).ok();
        std::fs::write(&path, format_unit(argv))?;
        let error = if !systemctl(&["daemon-reload"]) {
            failed("systemctl --user daemon-reload", "failed")
        } else if !systemctl(&["enable", &self.unit_name]) {
            failed("systemctl --user enable", &self.unit_name)
        } else {
            return Ok(());
        };
        // Put back the earlier registration, or leave no unit that systemd never accepted.
        let _ = match previous {
            Some(text) => std::fs::write(&path, text),
            None => std::fs::remove_file(&path),
        };
        let _ = systemctl(&["daemon-reload"]);
        Err(error)
    }

    fn unregister(&self, item: AutostartItem) -> Result<()> {
        if item == AutostartItem::Desktop || !self.available() {
            return Err(PlatformError::Unsupported);
        }
        let path = self.unit_path()?;
        if !path.exists() {
            return Ok(());
        }
        if !systemctl(&["disable", &self.unit_name]) {
            return Err(failed("systemctl --user disable", &self.unit_name));
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(PlatformError::Io(e)),
        }
        if !systemctl(&["daemon-reload"]) {
            return Err(failed("systemctl --user daemon-reload", "failed"));
        }
        Ok(())
    }

    fn mechanism(&self) -> &'static str {
        "systemd"
    }
}

fn env_non_empty(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

struct LinuxPaths;

impl Paths for LinuxPaths {
    fn home(&self) -> Result<PathBuf> {
        env_non_empty("HOME").ok_or_else(|| PlatformError::Failed("HOME is not set".to_string()))
    }

    fn cli_exe_name(&self) -> &'static str {
        "alweice-hub"
    }

    fn background_exe_name(&self) -> &'static str {
        "alweice-hub"
    }
}

fn kill_force(pid: u32) -> Result<()> {
    // kill() treats 0 and negative values as process groups.
    let Ok(raw) = i32::try_from(pid) else {
        return Err(failed("not a process id", pid));
    };
    if raw <= 0 {
        return Err(failed("not a process id", pid));
    }
    // SAFETY: plain syscall with a positive pid.
    if unsafe { libc::kill(raw, libc::SIGKILL) } == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(PlatformError::Io(err))
    }
}

/// Upper bound for the fallback loop; `_SC_OPEN_MAX` can be around 1e9 in containers. Kernels
/// without CLOSE_RANGE_CLOEXEC still pass descriptors above it to the child.
const FALLBACK_FD_LIMIT: libc::c_long = 1 << 16;

/// The end of the fallback loop. Read before fork: sysconf is not async-signal-safe.
fn fallback_fd_end() -> libc::c_int {
    // SAFETY: plain libc call.
    let max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let max = if max < 0 {
        1024
    } else {
        max.min(FALLBACK_FD_LIMIT)
    };
    max as libc::c_int
}

/// Marks every descriptor from 3 up close-on-exec, so the program started by exec inherits none
/// of them. Close-on-exec instead of close keeps the pipe std uses to report a failed exec.
/// Only async-signal-safe calls: this runs between fork and exec.
fn cloexec_fds_from_3(fallback_end: libc::c_int) {
    // musl has no close_range wrapper, so call the syscall directly. CLOSE_RANGE_CLOEXEC needs
    // Linux 5.11; older kernels fail with ENOSYS or EINVAL and take the loop.
    // SAFETY: close_range/fcntl only change descriptor flags of this (forked) process.
    unsafe {
        if libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        ) == 0
        {
            return;
        }
        for fd in 3..fallback_end {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

/// Starts `exe` in a new session with stdio on /dev/null and no other inherited descriptor.
/// The child is not waited for: it stays a zombie until this process exits, if it ends first.
fn spawn_detached(exe: &Path, args: &[String]) -> Result<u32> {
    let fallback_end = fallback_fd_end();
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the hook only calls setsid, close_range and fcntl, all async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            cloexec_fds_from_3(fallback_end);
            Ok(())
        });
    }
    let child = cmd
        .spawn()
        .map_err(|e| failed(&format!("cannot start {}", exe.display()), e))?;
    Ok(child.id())
}

struct LinuxProcesses;

impl Processes for LinuxProcesses {
    fn is_alive(&self, pid: u32) -> bool {
        procs::is_alive(pid)
    }

    fn start_time(&self, pid: u32) -> Option<SystemTime> {
        procs::start_time(pid)
    }

    fn exe_path(&self, pid: u32) -> Option<PathBuf> {
        procs::exe_path(pid)
    }

    fn exe_paths(&self) -> Vec<PathBuf> {
        procs::exe_paths()
    }

    fn kill_force(&self, pid: u32) -> Result<()> {
        kill_force(pid)
    }

    fn spawn_detached(&self, exe: &Path, args: &[String]) -> Result<u32> {
        spawn_detached(exe, args)
    }

    fn terminate_self(&self) -> ! {
        // SAFETY: _exit only ends the process; it never returns.
        unsafe { libc::_exit(1) }
    }
}

struct LinuxSignals;

impl Signals for LinuxSignals {
    fn wait_for_stop_signal(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        use tokio::signal::unix::{SignalKind, signal};
        async fn wait_for(kind: SignalKind, name: &str) {
            match signal(kind) {
                Ok(mut s) => {
                    if s.recv().await.is_none() {
                        std::future::pending::<()>().await;
                    }
                }
                Err(e) => {
                    eprintln!("{name} will not stop the hub: {e}");
                    std::future::pending::<()>().await;
                }
            }
        }
        Box::pin(async {
            tokio::select! {
                () = wait_for(SignalKind::interrupt(), "SIGINT") => {}
                () = wait_for(SignalKind::terminate(), "SIGTERM") => {}
            }
        })
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    trimmed_dir(a) == trimmed_dir(b)
}

/// Searches a PATH value for `alweice-hub`.
pub fn find_in(path_var: &OsStr, exclude_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_in_dirs(
        std::env::split_paths(path_var),
        &["alweice-hub"],
        exclude_dirs,
        same_dir,
    )
}

struct LinuxPathEnv;

impl PathEnv for LinuxPathEnv {
    fn find_other_cli(&self, exclude_dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
        Ok(std::env::var_os("PATH").and_then(|path| find_in(&path, exclude_dirs)))
    }

    /// Only the Windows desktop app's installer changes the user's PATH.
    fn add_user_path(&self, _dir: &Path) -> Result<()> {
        Err(PlatformError::Unsupported)
    }

    fn remove_user_path(&self, _dir: &Path) -> Result<()> {
        Err(PlatformError::Unsupported)
    }
}

/// There is no desktop app on Linux.
struct NoDesktop;

impl Session for NoDesktop {
    fn has_interactive_desktop(&self) -> bool {
        false
    }
}

pub fn parse_linger(output: &str) -> Option<bool> {
    match output.trim() {
        "Linger=yes" => Some(true),
        "Linger=no" => Some(false),
        _ => None,
    }
}

fn user_name() -> Option<String> {
    if let Some(user) = std::env::var("USER").ok().filter(|u| !u.is_empty()) {
        return Some(user);
    }
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes into `pwd` and `buf`, which outlive the call.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_name.is_null() {
        return None;
    }
    // SAFETY: pw_name points into `buf` and is NUL-terminated.
    let name = unsafe { CStr::from_ptr(pwd.pw_name) };
    name.to_str().ok().map(str::to_string)
}

struct LoginctlLinger;

impl Linger for LoginctlLinger {
    fn lingering(&self) -> Option<bool> {
        let user = user_name()?;
        let out = run_with_timeout("loginctl", &["show-user", &user, "-p", "Linger"])?;
        if !out.status.success() {
            return None;
        }
        parse_linger(&String::from_utf8_lossy(&out.stdout))
    }
}

/// Linux answers a connect to a closed loopback port with "refused" right away.
pub(crate) fn connect_loopback(port: u16, timeout: Duration) -> io::Result<TcpStream> {
    connect_std(port, timeout)
}

/// The desktop app is Windows only; Linux has no taskbar setting to follow.
#[cfg(feature = "desktop")]
struct DarkTaskbar;

#[cfg(feature = "desktop")]
impl crate::TrayTheme for DarkTaskbar {
    fn is_light_taskbar(&self) -> bool {
        false
    }
}

struct LinuxNet;

impl Net for LinuxNet {
    fn connect_loopback(&self, port: u16, timeout: Duration) -> io::Result<TcpStream> {
        connect_loopback(port, timeout)
    }
}

pub(crate) fn native(service_name: Option<String>, data_dir_override: Option<PathBuf>) -> Platform {
    let unit_name = format!(
        "{}.service",
        service_name.as_deref().unwrap_or("alweice-hub")
    );
    let config_dir = env_non_empty("XDG_CONFIG_HOME")
        .or_else(|| env_non_empty("HOME").map(|home| home.join(".config")));
    Platform {
        autostart: Box::new(SystemdAutostart {
            config_dir,
            unit_name,
        }),
        paths: Box::new(LinuxPaths),
        processes: Box::new(LinuxProcesses),
        signals: Box::new(LinuxSignals),
        path_env: Box::new(LinuxPathEnv),
        session: Box::new(NoDesktop),
        linger: Box::new(LoginctlLinger),
        net: Box::new(LinuxNet),
        #[cfg(feature = "desktop")]
        tray_theme: Box::new(DarkTaskbar),
        data_dir_override,
    }
}

#[cfg(test)]
mod tests;
