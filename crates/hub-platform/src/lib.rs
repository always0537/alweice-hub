//! Everything that differs between operating systems, behind the [`Platform`] trait.
//! `hub-core` and `hub-cli` only talk to the OS through this crate.

use std::ffi::OsStr;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

mod common;
#[cfg(any(test, feature = "fake"))]
mod fake;
mod paths;
mod process;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod win;

#[cfg(unix)]
use unix as os;
#[cfg(windows)]
use win as os;
#[cfg(not(any(windows, unix)))]
compile_error!("hub-platform supports Windows and Linux");

#[cfg(any(test, feature = "fake"))]
pub use fake::FakePlatform;
pub use paths::NotAbsolute;

/// How long an agent CLI's `--version` may take.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// The executable `name` in the folders of `path_env` (a PATH value; `None` finds nothing).
/// Windows tries each `PATHEXT` extension (`claude.exe`, `claude.cmd`, ...); Linux wants a file
/// with an execute bit. These are plain functions rather than [`Platform`] methods: their inputs
/// (the PATH value, the timeout) are what tests replace, so there is nothing to fake.
pub fn find_executable(name: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    os::find_executable(name, path_env?)
}

/// Runs `<path> --version` without a shell (a Windows `.cmd`/`.bat` through `cmd.exe /d /c`)
/// and returns the first line of its stdout, trimmed. `None` when it fails to start, exits
/// non-zero, prints nothing, or runs longer than `timeout` (it and everything it started are
/// killed then). Also `None`, without running it, for a Windows batch file whose path holds
/// `%` (cmd would expand it).
pub fn run_version(path: &Path, timeout: Duration) -> Option<String> {
    process::first_line(os::version_command(path)?, timeout)
}

/// The one spelling of a folder a user typed, without asking the file system: a leading `~`
/// (alone or before a separator) becomes `home`, `.` and `..` are resolved (never above the
/// root), and a trailing separator goes. Windows: only `X:\…` and `\\server\share\…` are
/// absolute (`\foo` and `C:foo` are not) and `/` becomes `\`. Linux: only `/…` is absolute.
/// `~user` is not supported and counts as relative.
pub fn normalize_dir(raw: &str, home: &Path) -> Result<PathBuf, NotAbsolute> {
    paths::normalize(raw, &home.to_string_lossy(), os::PATH_STYLE).map(PathBuf::from)
}

/// What every spelling of the same folder has in common, for finding duplicates: the
/// normalized path, lower-cased on Windows.
pub fn dir_key(normalized: &Path) -> String {
    paths::key(&normalized.to_string_lossy(), os::PATH_STYLE)
}

/// What `home_dir` reports when the home folder variable is missing or empty.
pub const NO_HOME_MESSAGE: &str = "Cannot find the home folder.";

/// Completes when the user asks the process to stop.
pub type ShutdownFuture = Pin<Box<dyn Future<Output = io::Result<()>> + Send + 'static>>;

pub trait Platform: Send + Sync {
    /// Windows `USERPROFILE`, Linux `HOME`; an error when it is missing or empty.
    fn home_dir(&self) -> io::Result<PathBuf>;

    /// Creates the folder (and its parents) when missing. Linux sets it to `0700`, also when it
    /// already exists; Windows keeps the ACL it inherits (folders under the user's profile are
    /// already private).
    fn create_private_dir(&self, path: &Path) -> io::Result<()>;

    /// Replaces `path` with `bytes` so that only the current user can read it. The content goes
    /// into a temporary file in the same folder whose permissions are set before anything is
    /// written, which is then renamed over `path`. Linux: mode `0600`. Windows: inheritance
    /// removed; only the current user, SYSTEM and Administrators, each with full control.
    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;

    /// Linux: SIGINT or SIGTERM. Windows: Ctrl+C, Ctrl+Break or closing the console window.
    /// Listening starts when this is called (inside a Tokio runtime), so call it before telling
    /// anyone the process is running.
    fn wait_for_shutdown(&self) -> ShutdownFuture;
}

/// The implementation for the OS this was compiled for.
pub struct NativePlatform;

impl Platform for NativePlatform {
    fn home_dir(&self) -> io::Result<PathBuf> {
        common::home_from(std::env::var_os(os::HOME_VAR))
    }

    fn create_private_dir(&self, path: &Path) -> io::Result<()> {
        os::create_private_dir(path)
    }

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        os::write_private_file(path, bytes)
    }

    fn wait_for_shutdown(&self) -> ShutdownFuture {
        os::wait_for_shutdown()
    }
}

pub fn native() -> Arc<dyn Platform> {
    Arc::new(NativePlatform)
}

/// OS checks for the tests of other crates, so they need no OS-specific code of their own.
#[cfg(any(test, feature = "fake"))]
pub mod testing {
    use std::io;
    use std::path::Path;

    /// `None` when the file's permissions are what `write_private_file` sets, otherwise what
    /// differs.
    pub fn private_file_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::private_file_problem(path)
    }

    /// `None` when the folder's permissions are what `create_private_dir` sets.
    pub fn private_dir_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::private_dir_problem(path)
    }

    /// Sends the process what Ctrl+C in its terminal would. `Ok(false)` where a test cannot do
    /// that (Windows: the process does not share the test's console).
    pub fn interrupt(pid: u32) -> io::Result<bool> {
        crate::os::check::interrupt(pid)
    }

    /// Puts into `dir` an executable called `name` (Windows: `name.cmd`; Linux: a shell script)
    /// whose first line of output is `output`. `output` must be plain text: letters, digits,
    /// spaces, dots and parentheses.
    pub fn write_fake_cli(dir: &Path, name: &str, output: &str) -> io::Result<std::path::PathBuf> {
        crate::os::check::write_fake_cli(dir, name, output)
    }
}
