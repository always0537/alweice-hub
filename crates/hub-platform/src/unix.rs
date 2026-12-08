//! Linux: permissions are file modes.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use crate::common::replace_file;
use crate::paths::Style;

pub(crate) const HOME_VAR: &str = "HOME";

pub(crate) const PATH_STYLE: Style = Style::Unix;

/// See `crate::release_asset_name`.
pub(crate) fn release_asset_name() -> Option<&'static str> {
    if cfg!(target_arch = "x86_64") {
        Some("alweice-hub-x86_64-unknown-linux-musl")
    } else if cfg!(target_arch = "aarch64") {
        Some("alweice-hub-aarch64-unknown-linux-musl")
    } else {
        None
    }
}

/// Mode `0o755`.
pub(crate) fn make_executable(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(0o755))
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// `<dir>/<name>` for each folder of `path_env`: the first that is a file with an execute bit.
/// Relative folders in PATH are skipped.
pub(crate) fn find_executable(name: &str, path_env: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable_file(p))
}

/// `<path> --version`, run directly (no shell).
pub(crate) fn version_command(path: &Path) -> Option<Command> {
    let mut cmd = Command::new(path);
    cmd.arg("--version");
    Some(cmd)
}

/// The child leads a new process group, so it and everything it starts can be killed at once.
pub(crate) fn prepare_group(cmd: &mut Command) {
    cmd.process_group(0);
}

pub(crate) struct ProcessGroup(libc::pid_t);

impl ProcessGroup {
    pub(crate) fn attach(child: &Child) -> io::Result<ProcessGroup> {
        libc::pid_t::try_from(child.id())
            .map(ProcessGroup)
            .map_err(io::Error::other)
    }

    /// The group the tokio child leads (it was started with `process_group(0)`).
    #[cfg(feature = "process")]
    pub(crate) fn attach_tokio(child: &tokio::process::Child) -> io::Result<ProcessGroup> {
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("the child has already exited"))?;
        libc::pid_t::try_from(pid)
            .map(ProcessGroup)
            .map_err(io::Error::other)
    }

    pub(crate) fn kill(&self) {
        // SAFETY: plain kill(2) on the group the child leads; a group that is gone is ESRCH.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

/// Whether the child has exited, without reaping it: while it is a zombie its pid (which is also
/// its group's id) cannot be given to another process, so killing the group afterwards cannot
/// hit someone else.
pub(crate) fn has_exited(child: &mut Child) -> io::Result<bool> {
    let pid = libc::id_t::from(child.id());
    // SAFETY: a zeroed siginfo_t is valid; waitid fills it in, or leaves si_pid 0 with WNOHANG
    // when the child is still running.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    if unsafe { libc::waitid(libc::P_PID, pid, &mut info, options) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: reading the pid field waitid filled in (or left 0).
    Ok(unsafe { info.si_pid() } != 0)
}

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file(path, bytes, |tmp| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)?;
        // The umask can only take bits away; set it exactly anyway, before anything is written.
        file.set_permissions(Permissions::from_mode(0o600))?;
        Ok(file)
    })
}

pub(crate) fn wait_for_shutdown() -> crate::ShutdownFuture {
    use tokio::signal::unix::{SignalKind, signal};
    // Listen now, not when the future is first polled: a signal in between would end the
    // process without a clean stop.
    let signals =
        signal(SignalKind::interrupt()).and_then(|int| Ok((int, signal(SignalKind::terminate())?)));
    Box::pin(async move {
        let (mut int, mut term) = signals?;
        tokio::select! {
            _ = int.recv() => {}
            _ = term.recv() => {}
        }
        Ok(())
    })
}

/// Checks for tests here and in other crates.
#[cfg(any(test, feature = "fake"))]
pub(crate) mod check {
    use super::*;

    fn mode_problem(path: &Path, want: u32) -> io::Result<Option<String>> {
        let mode = fs::metadata(path)?.permissions().mode() & 0o777;
        Ok((mode != want).then(|| format!("mode {mode:o}, want {want:o}")))
    }

    pub(crate) fn private_file_problem(path: &Path) -> io::Result<Option<String>> {
        mode_problem(path, 0o600)
    }

    pub(crate) fn private_dir_problem(path: &Path) -> io::Result<Option<String>> {
        mode_problem(path, 0o700)
    }

    /// Sends SIGINT, as Ctrl+C in a terminal does.
    pub(crate) fn interrupt(pid: u32) -> io::Result<bool> {
        let status = std::process::Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status()?;
        if status.success() {
            Ok(true)
        } else {
            Err(io::Error::other(format!("kill -INT {pid}: {status}")))
        }
    }

    pub(crate) fn write_fake_cli(dir: &Path, name: &str, output: &str) -> io::Result<PathBuf> {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\necho '{output}'\n"))?;
        fs::set_permissions(&path, Permissions::from_mode(0o755))?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::tmp_leftovers;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn new_dir_is_0700() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        create_private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
    }

    #[test]
    fn existing_dir_is_reset_to_0700() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        fs::create_dir(&sub).unwrap();
        fs::set_permissions(&sub, Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
    }

    use std::time::{Duration, Instant};

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&p, Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn release_asset_name_matches_the_release() {
        let expected = if cfg!(target_arch = "x86_64") {
            Some("alweice-hub-x86_64-unknown-linux-musl")
        } else if cfg!(target_arch = "aarch64") {
            Some("alweice-hub-aarch64-unknown-linux-musl")
        } else {
            None
        };
        assert_eq!(crate::release_asset_name(), expected);
    }

    #[test]
    fn make_executable_sets_the_execute_bits() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("tool");
        fs::write(&f, b"contents").unwrap();
        fs::set_permissions(&f, Permissions::from_mode(0o600)).unwrap();
        crate::make_executable(&f).unwrap();
        assert_eq!(mode(&f), 0o755);
        assert_eq!(fs::read(&f).unwrap(), b"contents");
    }

    #[test]
    fn finds_executables_on_the_path() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        script(b.path(), "foo", "echo 1");
        fs::write(a.path().join("foo"), b"not executable").unwrap();
        fs::create_dir(a.path().join("bar")).unwrap();
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(
            crate::find_executable("foo", Some(&path)),
            Some(b.path().join("foo"))
        );
        assert_eq!(crate::find_executable("bar", Some(&path)), None);
        assert_eq!(crate::find_executable("baz", Some(&path)), None);
        assert_eq!(crate::find_executable("foo", None), None);
    }

    #[test]
    fn version_is_the_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("with space");
        fs::create_dir(&sub).unwrap();
        let p = script(&sub, "foo", "echo '  2.1.3 (Foo) '; echo second");
        assert_eq!(
            crate::run_version(&p, Duration::from_secs(5)).as_deref(),
            Some("2.1.3 (Foo)")
        );
    }

    #[test]
    fn failing_or_silent_programs_have_no_version() {
        let dir = tempfile::tempdir().unwrap();
        let fail = script(dir.path(), "fail", "echo 1.0; exit 3");
        assert_eq!(crate::run_version(&fail, Duration::from_secs(5)), None);
        let silent = script(dir.path(), "silent", "echo '   '; echo 2.0 >&2");
        assert_eq!(crate::run_version(&silent, Duration::from_secs(5)), None);
        assert_eq!(
            crate::run_version(&dir.path().join("missing"), Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn a_program_that_never_ends_is_killed_at_the_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let slow = script(dir.path(), "slow", "sleep 30");
        let started = Instant::now();
        assert_eq!(crate::run_version(&slow, Duration::from_secs(1)), None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_child_left_holding_stdout_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let p = script(dir.path(), "bg", "echo 3.4.5; sleep 30 &");
        let started = Instant::now();
        assert_eq!(
            crate::run_version(&p, Duration::from_secs(20)).as_deref(),
            Some("3.4.5")
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn normalizes_linux_paths() {
        let home = Path::new("/home/x");
        assert_eq!(
            crate::normalize_dir("~/./.claude/", home).unwrap(),
            PathBuf::from("/home/x/.claude")
        );
        assert_eq!(
            crate::normalize_dir("a/../b", home),
            Err(crate::NotAbsolute)
        );
        assert_ne!(
            crate::dir_key(Path::new("/home/X")),
            crate::dir_key(Path::new("/home/x"))
        );
    }

    #[test]
    fn file_is_0600() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        write_private_file(&f, b"secret").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"secret");
        assert_eq!(mode(&f), 0o600);
    }

    #[test]
    fn overwriting_keeps_0600() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        fs::write(&f, b"old").unwrap();
        fs::set_permissions(&f, Permissions::from_mode(0o644)).unwrap();
        write_private_file(&f, b"new").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"new");
        assert_eq!(mode(&f), 0o600);
        write_private_file(&f, b"newer").unwrap();
        assert_eq!(mode(&f), 0o600);
        assert!(tmp_leftovers(dir.path()).is_empty());
    }
}
