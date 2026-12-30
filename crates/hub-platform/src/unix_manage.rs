//! Linux: processes (creation time, alive, terminate, detached start), systemd user services
//! and linger. Run values do not exist here.

use std::ffi::{CStr, OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Login start is a systemd user service here, not a Run value.
pub(crate) const HAS_RUN_VALUES: bool = false;

/// How long `systemctl` and `loginctl` may take.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// `close_range(2)` flag: mark the fds close-on-exec instead of closing them.
const CLOSE_RANGE_CLOEXEC: libc::c_uint = 4;
/// Where the fallback stops marking fds close-on-exec.
const MAX_FD_FALLBACK: libc::c_int = 65_536;

fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "not available on Linux")
}

/// The command name in `/proc/<pid>/stat` and the fields after it: index 0 is field 3 (state),
/// so field `n` is at `n - 3`. The name may hold spaces and parentheses, and end in the middle of
/// a character, as the kernel cuts it at 15 bytes.
pub(crate) fn stat(pid: u32) -> Option<(String, Vec<String>)> {
    let bytes = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let (start, end) = (text.find('(')?, text.rfind(')')?);
    let fields = text[end + 1..].split_whitespace().map(str::to_string);
    Some((text.get(start + 1..end)?.to_string(), fields.collect()))
}

fn stat_fields(pid: u32) -> Option<Vec<String>> {
    stat(pid).map(|(_, fields)| fields)
}

fn boot_time_secs() -> Option<u64> {
    fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

/// Field 22 of `/proc/<pid>/stat` (clock ticks after boot) plus the boot time, in
/// milliseconds. `None` for a process that does not exist or is a zombie.
pub(crate) fn process_started_at(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    let fields = stat_fields(pid)?;
    if fields.first().map(String::as_str) == Some("Z") {
        return None;
    }
    let ticks: u64 = fields.get(22 - 3)?.parse().ok()?;
    // SAFETY: plain sysconf call.
    let per_sec = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let per_sec = u64::try_from(per_sec).ok().filter(|&t| t > 0)?;
    Some(boot_time_secs()? * 1000 + ticks * 1000 / per_sec)
}

pub(crate) fn is_alive(pid: u32) -> bool {
    pid != 0
        && stat_fields(pid)
            .is_some_and(|f| f.first().is_some_and(|state| state != "Z" && state != "X"))
}

pub(crate) fn terminate(pid: u32) -> io::Result<()> {
    let pid = libc::pid_t::try_from(pid)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| io::Error::other("not a process id"))?;
    // SAFETY: plain kill(2).
    if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(err)
    }
}

/// Marks every fd from 3 up close-on-exec. Runs between fork and exec, so it only makes
/// async-signal-safe calls.
pub(crate) fn cloexec_from_3() {
    // SAFETY: close_range(2) through syscall(2); fails with ENOSYS on kernels before 5.11.
    let done = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            CLOSE_RANGE_CLOEXEC,
        )
    } == 0;
    if !done {
        for fd in 3..MAX_FD_FALLBACK {
            // SAFETY: fcntl on an fd that is not open fails with EBADF, which is fine.
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
    }
}

/// Starts `exe` in a session of its own (`setsid`), with `/dev/null` as stdin, stdout and
/// stderr and no other fd: every fd from 3 up is made close-on-exec first, so one this process
/// inherited without that flag (a caller's pipe) is not passed on.
pub(crate) fn spawn_detached(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
) -> io::Result<u32> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in env_remove {
        cmd.env_remove(name);
    }
    // SAFETY: the closure only calls setsid(2), syscall(2) and fcntl(2), which are
    // async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            cloexec_from_3();
            Ok(())
        });
    }
    let child = cmd
        .spawn()
        .map_err(|e| io::Error::other(format!("cannot start {}: {e}", exe.display())))?;
    // Not waited for: when this process exits, init (or the closest subreaper) adopts it.
    Ok(child.id())
}

/// `systemd-run`'s arguments to run `exe args` in a scope of its own under the user manager,
/// as that very process (`--scope`), removed once it ends even when it failed (`--collect`).
fn systemd_run_args(exe: &Path, args: &[OsString]) -> Vec<OsString> {
    let mut all: Vec<OsString> = ["--user", "--scope", "--collect", "--quiet", "--"]
        .into_iter()
        .map(OsString::from)
        .collect();
    all.push(exe.as_os_str().to_os_string());
    all.extend_from_slice(args);
    all
}

pub(crate) fn spawn_outside_service(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
    under_service: bool,
) -> io::Result<u32> {
    if !under_service {
        return spawn_detached(exe, args, cwd, env_remove);
    }
    // Found on PATH, as `systemctl` is.
    spawn_detached(
        Path::new("systemd-run"),
        &systemd_run_args(exe, args),
        cwd,
        env_remove,
    )
}

/// A new session is out of the terminal of the caller already.
pub(crate) fn spawn_beside(
    _beside: u32,
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
) -> io::Result<u32> {
    spawn_detached(exe, args, cwd, env_remove)
}

/// Runs a program directly (no shell), with stdin on `/dev/null`, and waits up to 5 s; on
/// timeout it is killed and an error returned. Its exit status and what it printed on stdout.
/// A program that cannot be started keeps the error's kind (`NotFound` when it is not there).
fn run_capturing(program: &str, args: &[&str]) -> io::Result<(ExitStatus, String)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("cannot run {program}: {e}")))?;
    // Both pipes are read on threads of their own, so a program filling one never blocks.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut text);
            }
            let _ = tx.send(text);
        });
        rx
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let _ = stderr.recv_timeout(Duration::from_millis(200));
                let out = stdout
                    .recv_timeout(Duration::from_millis(200))
                    .unwrap_or_default();
                return Ok((status, out));
            }
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("{program} {} took longer than 5 s", args.join(" ")),
                ));
            }
        }
    }
}

/// [`run_capturing`] without its output.
fn run(program: &str, args: &[&str]) -> io::Result<ExitStatus> {
    run_capturing(program, args).map(|(status, _)| status)
}

/// Runs the program and turns a non-zero exit into an error.
fn run_ok(program: &str, args: &[&str]) -> io::Result<()> {
    let status = run(program, args)?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{program} {} failed: {status}",
            args.join(" ")
        )))
    }
}

fn systemctl(args: &[&str]) -> io::Result<()> {
    let mut full = vec!["--user"];
    full.extend_from_slice(args);
    run_ok("systemctl", &full)
}

fn unit_file(name: &str) -> String {
    format!("{name}.service")
}

/// `$XDG_CONFIG_HOME/systemd/user`, otherwise `<home>/.config/systemd/user`.
pub(crate) fn unit_dir(home: &Path) -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(base) if Path::new(&base).is_absolute() => PathBuf::from(base),
        _ => home.join(".config"),
    }
    .join("systemd")
    .join("user")
}

pub(crate) fn user_services_available() -> bool {
    systemctl(&["show-environment"]).is_ok()
}

pub(crate) fn write_user_unit(home: &Path, name: &str, contents: &str) -> io::Result<()> {
    let dir = unit_dir(home);
    fs::create_dir_all(&dir)?;
    crate::common::replace_file(&dir.join(unit_file(name)), contents.as_bytes(), |tmp| {
        fs::File::create_new(tmp)
    })?;
    systemctl(&["daemon-reload"])
}

pub(crate) fn user_unit_exists(home: &Path, name: &str) -> bool {
    unit_dir(home).join(unit_file(name)).is_file()
}

pub(crate) fn enable_user_unit(name: &str) -> io::Result<()> {
    systemctl(&["enable", &unit_file(name)])
}

pub(crate) fn disable_user_unit(name: &str) -> io::Result<()> {
    systemctl(&["disable", &unit_file(name)])
}

pub(crate) fn user_unit_enabled(name: &str) -> bool {
    systemctl(&["is-enabled", "--quiet", &unit_file(name)]).is_ok()
}

pub(crate) fn start_user_unit(name: &str) -> io::Result<()> {
    systemctl(&["start", &unit_file(name)])
}

pub(crate) fn stop_user_unit_no_block(name: &str) -> io::Result<()> {
    systemctl(&["stop", "--no-block", &unit_file(name)])
}

pub(crate) fn linger_enabled(user: &str) -> bool {
    Path::new("/var/lib/systemd/linger").join(user).exists()
}

/// What `loginctl show-user <user> -p Linger --value` answered: on only for a success that
/// printed `yes`.
fn loginctl_says_linger(success: bool, stdout: &str) -> bool {
    success && stdout.trim() == "yes"
}

/// `None` only when `loginctl` is not there (no systemd); any other failure counts as off.
pub(crate) fn linger_without_user_bus(user: &str) -> Option<bool> {
    match run_capturing("loginctl", &["show-user", user, "-p", "Linger", "--value"]) {
        Ok((status, stdout)) => Some(loginctl_says_linger(status.success(), &stdout)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(false),
    }
}

/// `loginctl --no-ask-password enable-linger <user>`; succeeds only when linger is on
/// afterwards. `--no-ask-password` makes polkit refuse rather than prompt.
pub(crate) fn enable_linger_no_ask(user: &str) -> io::Result<()> {
    if linger_enabled(user) {
        return Ok(());
    }
    run_ok("loginctl", &["--no-ask-password", "enable-linger", user])?;
    if linger_enabled(user) {
        Ok(())
    } else {
        Err(io::Error::other("linger is still off"))
    }
}

/// What `f` takes from the effective user's entry in the password database.
fn password_entry<T>(f: impl FnOnce(&libc::passwd) -> Option<T>) -> io::Result<T> {
    // SAFETY: getpwuid_r writes into `pwd` and `buf`, whose sizes are passed; `result` points
    // at `pwd` on success, whose strings are in `buf`.
    unsafe {
        let uid = libc::geteuid();
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0 as libc::c_char; 16 * 1024];
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result);
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        (!result.is_null())
            .then(|| f(&pwd))
            .flatten()
            .ok_or_else(|| io::Error::other(format!("no user with id {uid}")))
    }
}

/// The name of the effective user, from the password database (not `$USER`).
pub(crate) fn current_user_name() -> io::Result<String> {
    password_entry(|pwd| {
        // SAFETY: a string of the entry, which is NUL-terminated when it is there.
        let name = (!pwd.pw_name.is_null()).then(|| unsafe { CStr::from_ptr(pwd.pw_name) })?;
        Some(name.to_string_lossy().into_owned())
    })
}

/// The login shell of the effective user, from the password database (not `$SHELL`).
pub(crate) fn login_shell() -> io::Result<PathBuf> {
    password_entry(|pwd| {
        // SAFETY: as in `current_user_name`.
        let shell = (!pwd.pw_shell.is_null()).then(|| unsafe { CStr::from_ptr(pwd.pw_shell) })?;
        Some(PathBuf::from(OsStr::from_bytes(shell.to_bytes())))
    })
}

pub(crate) fn computer_name() -> io::Result<String> {
    // The kernel's limit is 64 bytes; the last one stays 0, as a cut name may not end with one.
    let mut name = [0u8; 256];
    // SAFETY: the length passed is within `name`, which outlives the call.
    let rc = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let whole = CStr::from_bytes_until_nul(&name).map_err(io::Error::other)?;
    let whole = whole.to_string_lossy();
    let short = whole.split('.').next().unwrap_or_default();
    Ok(short.to_string())
}

/// No job objects here: a process started with `setsid` outlives the session.
pub(crate) fn bound_to_session() -> bool {
    false
}

pub(crate) fn run_value_get(_name: &str) -> io::Result<Option<String>> {
    Err(unsupported())
}

pub(crate) fn run_value_set(_name: &str, _command: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn run_value_remove(_name: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn run_value_disabled_in_task_manager(_name: &str) -> bool {
    false
}

pub(crate) fn run_value_enable_in_task_manager(_name: &str) -> io::Result<()> {
    Ok(())
}

pub(crate) fn has_console_window() -> bool {
    false
}

pub(crate) fn windows_build() -> Option<u32> {
    None
}

pub(crate) fn user_path_add(
    bin: &Path,
    data_dir: &Path,
    names: &crate::OsNames,
) -> io::Result<bool> {
    crate::profile::add(bin, data_dir, &names.home)
}

pub(crate) fn user_path_remove(
    _bin: &Path,
    data_dir: &Path,
    names: &crate::OsNames,
) -> io::Result<()> {
    crate::profile::remove(data_dir, &names.home)
}

pub(crate) fn user_path_contains(bin: &Path, data_dir: &Path, names: &crate::OsNames) -> bool {
    crate::profile::contains(bin, data_dir, &names.home)
}

/// Linux unlinks a running executable's file; the process keeps running.
pub(crate) const CAN_DELETE_RUNNING_EXE: bool = true;

pub(crate) fn copy_self_to_temp() -> io::Result<PathBuf> {
    Err(unsupported())
}

/// No cleanup copies on Linux: nothing to remove.
pub(crate) fn remove_old_cleanup_copies() {}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn env_value(_name: &str) -> io::Result<Option<(String, bool)>> {
    Err(unsupported())
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn set_env_value(_name: &str, _text: &str, _expand: bool) -> io::Result<()> {
    Err(unsupported())
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn remove_env_value(_name: &str) -> io::Result<()> {
    Ok(())
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn set_startup_approved(_name: &str, _disabled: bool) -> io::Result<()> {
    Err(unsupported())
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn remove_startup_approved(_name: &str) -> io::Result<()> {
    Ok(())
}

pub(crate) fn remove_user_unit(home: &Path, name: &str) -> io::Result<()> {
    match fs::remove_file(unit_dir(home).join(unit_file(name))) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    systemctl(&["daemon-reload"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_a_start_time_and_is_alive() {
        let me = std::process::id();
        assert!(is_alive(me));
        assert!(process_started_at(me).is_some());
        assert!(!is_alive(0));
        assert_eq!(process_started_at(0), None);
    }

    #[test]
    fn a_zombie_is_not_alive() {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        // Not reaped yet: a zombie until wait().
        let deadline = Instant::now() + Duration::from_secs(5);
        while is_alive(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!is_alive(pid));
        assert_eq!(process_started_at(pid), None);
        child.wait().unwrap();
    }

    #[test]
    fn a_process_is_read_whatever_its_name() {
        let dir = tempfile::tempdir().unwrap();
        // 16 bytes: the kernel keeps 15, which cuts the last character.
        let program = dir.path().join("a) (終端機x");
        std::os::unix::fs::symlink("/bin/sleep", &program).unwrap();
        let mut child = Command::new(&program).arg("30").spawn().unwrap();
        let found = stat(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        let (name, fields) = found.unwrap();
        assert!(name.starts_with("a) (終端"), "{name}");
        assert_eq!(fields[1], std::process::id().to_string(), "its parent");
    }

    #[test]
    fn systemd_run_runs_the_program_in_a_scope() {
        let args = systemd_run_args(
            Path::new("/d/bin/alweice-hub"),
            &[
                OsString::from("update"),
                OsString::from("--result-file"),
                OsString::from("/d/update-result.json"),
            ],
        );
        assert_eq!(
            args,
            [
                "--user",
                "--scope",
                "--collect",
                "--quiet",
                "--",
                "/d/bin/alweice-hub",
                "update",
                "--result-file",
                "/d/update-result.json",
            ]
            .map(OsString::from)
        );
    }

    #[test]
    fn linger_without_bus_answers() {
        assert!(loginctl_says_linger(true, "yes\n"));
        assert!(!loginctl_says_linger(true, "no\n"));
        assert!(!loginctl_says_linger(true, ""));
        assert!(!loginctl_says_linger(false, "yes\n"));
    }

    #[test]
    fn a_missing_program_is_not_found() {
        let err = run_capturing("alweice-hub-no-such-program", &[]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn unit_dir_under_home() {
        // XDG_CONFIG_HOME is whatever the test runner has; only check the tail.
        assert!(unit_dir(Path::new("/h")).ends_with("systemd/user"));
    }

    #[test]
    fn the_current_user_has_a_name() {
        assert!(!current_user_name().unwrap().is_empty());
    }
}
