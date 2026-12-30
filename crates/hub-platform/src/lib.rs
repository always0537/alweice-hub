//! Everything that differs between operating systems, behind the [`Platform`] trait.
//! `hub-core` and `hub-cli` only talk to the OS through this crate.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

mod common;
mod contents;
#[cfg(any(test, feature = "fake"))]
mod fake;
mod paths;
mod process;
#[cfg(any(unix, test))]
mod profile;
pub mod pty;
#[cfg(feature = "process")]
mod run_once;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod unix_contents;
#[cfg(unix)]
mod unix_manage;
#[cfg(unix)]
mod unix_pty;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod win_contents;
#[cfg(windows)]
mod win_manage;
#[cfg(windows)]
mod win_pty;

#[cfg(unix)]
use unix as os;
#[cfg(unix)]
use unix_contents as os_contents;
#[cfg(unix)]
use unix_manage as manage;
#[cfg(windows)]
use win as os;
#[cfg(windows)]
use win_contents as os_contents;
#[cfg(windows)]
use win_manage as manage;
#[cfg(not(any(windows, unix)))]
compile_error!("hub-platform supports Windows and Linux");

#[cfg(any(test, feature = "fake"))]
pub use fake::{FAKE_STARTED_AT, FakePlatform, FakeState, Spawned};
pub use paths::NotAbsolute;
pub use process::first_line;
#[cfg(feature = "process")]
pub use run_once::{Finished, KillOnDrop, run_once};

/// How long an agent CLI's `--version` may take.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// The executable `name` in the folders of `path_env` (a PATH value; `None` finds nothing).
/// Windows tries each `PATHEXT` extension (`claude.exe`, `claude.cmd`, ...); Linux wants a file
/// with an execute bit. These are plain functions rather than [`Platform`] methods: their inputs
/// (the PATH value, the timeout) are what tests replace, so there is nothing to fake.
pub fn find_executable(name: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    os::find_executable(name, path_env?)
}

/// The name of this platform's executable on a GitHub Release (`asset` in
/// `.github/workflows/release.yml`; the two must stay the same): Windows x86_64
/// `alweice-hub-x86_64-pc-windows-msvc.exe`, Linux x86_64 `alweice-hub-x86_64-unknown-linux-musl`,
/// Linux aarch64 `alweice-hub-aarch64-unknown-linux-musl`; `None` where there is no release. Chosen
/// by operating system and CPU, not by the target this was built for: a test build for
/// `linux-gnu` gets the `musl` name too.
///
/// This and [`make_executable`] are plain functions rather than [`Platform`] methods: the asset
/// name only names what this build is, and setting the mode of a file the caller made needs no
/// OS state, so there is nothing to fake.
pub fn release_asset_name() -> Option<&'static str> {
    os::release_asset_name()
}

/// Makes `path` executable: mode `0o755` on Linux; nothing on Windows. See
/// [`release_asset_name`] for why this is not a [`Platform`] method.
pub fn make_executable(path: &Path) -> io::Result<()> {
    os::make_executable(path)
}

/// Whether `error` says the file is in use by another process: on Windows the sharing violation
/// (`ERROR_SHARING_VIOLATION`, os error 32), which a rename or copy gets while another process
/// holds the file open without sharing it, and which Rust reports as neither `PermissionDenied`
/// nor any other named kind; on Linux never (a file in use there does not refuse a rename or a
/// copy, and os error 32 is `EPIPE`). See [`release_asset_name`] for why this is not a
/// [`Platform`] method: it only reads the error the caller has.
pub fn is_file_in_use(error: &io::Error) -> bool {
    os::is_file_in_use(error)
}

/// How often something is tried that Windows refuses while a program looks at a file: one just
/// ended, or a virus scanner at files just written.
const TRIES: u32 = 20;
const TRY_AGAIN: Duration = Duration::from_millis(100);

/// Calls `f` again, for up to two seconds, while it fails as it does when another program has a
/// file open for a moment. Blocks.
pub fn patiently(mut f: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 1..TRIES {
        match f() {
            Err(e)
                if e.kind() == io::ErrorKind::PermissionDenied
                    || e.kind() == io::ErrorKind::DirectoryNotEmpty
                    || is_file_in_use(&e) =>
            {
                std::thread::sleep(TRY_AGAIN);
            }
            result => return result,
        }
    }
    f()
}

/// Renames `from` to `to` only when nothing is at `to`: when something is (a file, a folder, a
/// link), the error is `ErrorKind::AlreadyExists` and nothing has changed. A link is renamed
/// itself, not what it points to. It never crosses drives or file systems: such a move fails
/// rather than copying. Linux: `renameat2(RENAME_NOREPLACE)`; on a file system without it, a
/// file is hard-linked to `to` and then unlinked, and a folder is renamed after checking that
/// `to` is free (something made in between would be replaced). Windows: `MoveFileExW` without
/// `MOVEFILE_REPLACE_EXISTING`.
///
/// A plain function rather than a [`Platform`] method, and without a fake, which makes it an
/// exception to "every difference has a fake": its inputs are real paths the caller chose, and
/// tests rename real items in a temporary folder, so there is no OS state to fake.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    os::rename_no_replace(from, to)
}

/// The names [`replace_contents`] may use, none of them taken. All are in the target's folder
/// except `far_copy`, whose folder is made when it is needed.
#[derive(Debug, Clone, Copy)]
pub struct ReplacePaths<'a> {
    /// Where the new content is written first.
    pub temp: &'a Path,
    /// Windows: where the old file is for a moment while the new one takes its name.
    pub aside: &'a Path,
    /// Where the old content is kept while the file itself is written to. One still there
    /// afterwards is the only whole one.
    pub copy: &'a Path,
    /// Where that copy goes when the target's folder takes no new file.
    pub far_copy: &'a Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replaced {
    Done,
    /// `unchanged` said no: the file was left alone.
    Changed,
}

/// Gives the file at `target` (not a link) new `content` and keeps everything else about it.
/// `unchanged` is asked at the last moment whether the file is still the one the content was made
/// from. On an error the file has its old content, or `copy` (or `far_copy`) has it. A file this
/// user may not write to is `ErrorKind::PermissionDenied`, whatever its folder allows.
///
/// The content goes into a new file that then takes the name, so nobody reads half of it. Linux:
/// that file is given the owner, mode and extended attributes first. Windows: `ReplaceFileW`
/// keeps the ACL and the attributes. Where that cannot keep everything (a file with several names;
/// Linux: one mounted by itself, an owner or attribute this user may not set; Windows: a file this
/// user may write to but not delete) or the folder takes no new file, the file itself is written
/// to, after a copy of it is made.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like
/// [`rename_no_replace`]: it only changes real paths the caller chose, and tests replace real
/// files in a temporary folder, so there is no OS state to fake.
pub fn replace_contents(
    target: &Path,
    content: &[u8],
    paths: &ReplacePaths<'_>,
    unchanged: &dyn Fn() -> bool,
) -> io::Result<Replaced> {
    contents::replace_contents(target, content, paths, unchanged)
}

/// Makes a new link at `to` holding the same target as the link at `link`, word for word; what
/// the link points to is not read or copied. When something is at `to`, the error is
/// `ErrorKind::AlreadyExists`. Linux: `symlink`. Windows: a folder link (a junction too) becomes
/// a folder symbolic link, any other a file symbolic link; making one needs Developer Mode or an
/// administrator, and without either this fails with the system's error and makes nothing.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like
/// [`rename_no_replace`]: it only reads and makes real paths the caller chose, and tests copy
/// real links in a temporary folder, so there is no OS state to fake.
pub fn copy_link(link: &Path, to: &Path) -> io::Result<()> {
    os::copy_link(link, to)
}

/// The permission bits of `meta` (`mode & 0o7777`) on Linux; `None` on Windows, which has none.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like
/// [`rename_no_replace`]: it only reads the metadata the caller already has, so there is no OS
/// state to fake.
pub fn unix_mode(meta: &std::fs::Metadata) -> Option<u32> {
    os::unix_mode(meta)
}

/// Sets the permission bits of `path` (following a link) to `mode` on Linux; nothing on
/// Windows, which has none.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like
/// [`rename_no_replace`]: it only changes a real path the caller chose, and tests set the mode
/// of real files in a temporary folder, so there is no OS state to fake.
pub fn set_unix_mode(path: &Path, mode: u32) -> io::Result<()> {
    os::set_unix_mode(path, mode)
}

/// Makes the file at `path`, which must not be there, open for writing. On Linux it has the permission
/// bits `mode` (less the umask) from its first moment: with [`set_unix_mode`] after it was made,
/// someone could open it in between and read what is written later. Windows has none and ignores
/// `mode`.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like
/// [`rename_no_replace`]: it only makes a real file at a path the caller chose, and tests make it in
/// a temporary folder, so there is no OS state to fake.
pub fn create_new_with_mode(path: &Path, mode: u32) -> io::Result<std::fs::File> {
    os::create_new_with_mode(path, mode)
}

/// Sets the modification time of the file or folder at `path` (following a link) to `ms`
/// milliseconds since 1970 (earlier when negative). Windows opens it for its attributes only,
/// which a folder needs as well.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like
/// [`rename_no_replace`]: it only changes a real path the caller chose, and tests set the time
/// of real items in a temporary folder, so there is no OS state to fake.
pub fn set_modified(path: &Path, ms: i64) -> io::Result<()> {
    let time = if ms >= 0 {
        std::time::UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())
    } else {
        std::time::UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    };
    os::set_modified(path, time)
}

/// Makes a symbolic link at `at` holding `target` word for word, whether or not anything is
/// there. When something is at `at`, the error is `ErrorKind::AlreadyExists`. Linux: `symlink`.
/// Windows: a folder link when `target` (taken from `at`'s folder when relative) is a folder on
/// this machine now, else a file link; without the right to make links (no Developer Mode, not
/// an administrator) the error is `ErrorKind::Unsupported` and nothing is made.
///
/// A plain function rather than a [`Platform`] method, and without a fake, like [`copy_link`]:
/// it only makes a real path the caller chose, and tests make real links in a temporary
/// folder, so there is no OS state to fake.
pub fn make_link(target: &str, at: &Path) -> io::Result<()> {
    os::make_link(target, at)
}

/// Runs `<path> --version` without a shell (a Windows `.cmd`/`.bat` through `cmd.exe /d /c`)
/// and returns the first line of its stdout, trimmed. `None` when it fails to start, exits
/// non-zero, prints nothing, or runs longer than `timeout` (it and everything it started are
/// killed then). Also `None`, without running it, for a Windows batch file whose path holds
/// `%` (cmd would expand it).
pub fn run_version(path: &Path, timeout: Duration) -> Option<String> {
    process::first_line(os::version_command(path)?, timeout)
}

/// Starts `cmd` in a process group of its own: everything it starts is in the group too, and
/// [`ProcessGroup::kill`] ends them all. Windows: started suspended with no window, put in a
/// new Job object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), then let run; when the Job cannot be
/// made or the child cannot be put in it, the child is killed and the error returned, so it
/// never runs outside a Job. Linux: `process_group(0)`. A `.cmd`/`.bat` is given to the
/// standard library as it is (it runs it through `cmd.exe` and escapes the arguments).
///
/// This is a plain function rather than a [`Platform`] method, and has no fake, like
/// [`find_executable`] and [`run_version`]: its input (the program to run) is what tests
/// replace, with a fake CLI, and there is no OS state to fake.
#[cfg(feature = "process")]
pub fn spawn_grouped(
    mut cmd: tokio::process::Command,
) -> io::Result<(tokio::process::Child, ProcessGroup)> {
    os::prepare_group(cmd.as_std_mut());
    let mut child = cmd.spawn()?;
    match os::ProcessGroup::attach_tokio(&child) {
        Ok(group) => Ok((child, ProcessGroup(group))),
        Err(e) => {
            let _ = child.start_kill();
            Err(e)
        }
    }
}

/// [`spawn_grouped`], and the child also ends when this process does, however this process
/// ends: on Windows that is the Job object already (its last handle closes); on Linux the child
/// gets `SIGKILL` when its parent goes (`PR_SET_PDEATHSIG`), and is never started when the
/// parent is already gone. For processes of the core that must not outlive it.
///
/// Linux ties the child to the *thread* that starts it, not to the process: call this on a
/// thread that lives as long as the child should (a Tokio worker), never inside
/// `spawn_blocking`, whose idle threads exit after a few seconds and would take the child with
/// them.
#[cfg(feature = "process")]
pub fn spawn_grouped_tied(
    mut cmd: tokio::process::Command,
) -> io::Result<(tokio::process::Child, ProcessGroup)> {
    os::tie_to_parent(cmd.as_std_mut());
    spawn_grouped(cmd)
}

/// The folder of the OpenSSH client that comes with the system: Windows
/// `%SystemRoot%\System32\OpenSSH` when it exists; Linux has none (`ssh` is found on PATH).
/// A plain function like [`find_executable`]: it only reads a fact of this machine.
pub fn system_openssh_dir() -> Option<PathBuf> {
    os::system_openssh_dir()
}

/// The operating system this runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    Windows,
    Linux,
}

/// Which [`HostOs`] this is, for crates that may not check the OS themselves.
pub fn host_os() -> HostOs {
    os::HOST_OS
}

/// The process group of a child started with [`spawn_grouped`]. Dropping it does not end the
/// processes on Linux; on Windows closing the Job does.
#[cfg(feature = "process")]
pub struct ProcessGroup(os::ProcessGroup);

#[cfg(feature = "process")]
impl ProcessGroup {
    /// Ends the child and everything it started (Windows `TerminateJobObject`, Linux
    /// `kill(-pgid, SIGKILL)`). Ending a group that is already gone is not an error.
    pub fn kill(&self) {
        self.0.kill();
    }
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

/// Where folder browsing can start from: the drives on Windows (`C:\`, `D:\`…), `/` on Linux.
pub fn fs_roots() -> Vec<PathBuf> {
    os::fs_roots()
}

/// Whether the file system itself marks an item hidden, apart from a name starting with a dot:
/// the hidden attribute on Windows; Linux has no such mark. `meta` is the item's own metadata,
/// not followed through a link.
pub fn has_hidden_attribute(meta: &std::fs::Metadata) -> bool {
    os::has_hidden_attribute(meta)
}

/// The drive (Linux: the mounted file system) a path is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// Equal for two paths on the same drive, and only then.
    pub id: String,
    /// The topmost folder on that drive above the path (or the path itself): `C:\`, a folder a
    /// drive is mounted at, `/`, `/mnt/data`.
    pub root: PathBuf,
}

/// The drive `path` is on; `path` must exist. Links in it are followed, so a folder reached
/// through a link to another drive is on that drive. Linux: the device number of the resolved
/// path, and the topmost folder above it with the same device. Windows: the volume path
/// (`GetVolumePathNameW`) of the resolved path, written as the user sees it (`C:\`, not
/// `\\?\C:\`), lower-cased as the id.
///
/// This and [`create_trash_dir`] are plain functions rather than [`Platform`] methods, and have
/// no fake, an exception to "every difference has a fake": they only read or set up a real path
/// the caller chose, and tests use a temporary folder. Where tests need "another drive", hub-core
/// replaces the whole question with a fake of its own (the trash's `Volumes`).
pub fn volume_of(path: &Path) -> io::Result<Volume> {
    os::volume_of(path)
}

/// Makes the folder at `path` (and any missing folder above it) as a trash folder only this
/// user can open. Linux: mode `0700`. Windows: a protected DACL giving full control to the
/// current user, SYSTEM and Administrators only, inherited by what is made in it, so nothing is
/// taken from a drive root that lets every user read; and the hidden attribute. An item moved in
/// keeps its own ACL, but calling this again on a folder that already exists sets it up the same
/// way and passes the inheritable ACEs on to everything in it; one that another user owns is
/// refused (Linux: changing its mode fails; Windows: its owner is checked, since an owner can
/// always change the DACL back). A link (a Windows junction too)
/// at `path` is refused, before and after: the name can be guessed, and another user could put
/// one there to send the trash to a folder of theirs. See [`volume_of`] for why this is a plain
/// function.
pub fn create_trash_dir(path: &Path) -> io::Result<()> {
    refuse_link(path)?;
    os::create_trash_dir(path)?;
    refuse_link(path)
}

fn refuse_link(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} is a link, not a folder", path.display()),
        )),
        _ => Ok(()),
    }
}

/// What `home_dir` reports when the home folder variable is missing or empty.
pub const NO_HOME_MESSAGE: &str = "Cannot find the home folder.";

/// Completes when the user asks the process to stop.
pub type ShutdownFuture = Pin<Box<dyn Future<Output = io::Result<()>> + Send + 'static>>;

/// Where the user's PATH lives, as the CLI picked it (test builds pick test names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsNames {
    /// Windows: the value under `HKCU\Environment` (`Path`; a test name in test builds).
    pub path_value: String,
    /// Linux: the home folder whose shell start files get the PATH line.
    pub home: PathBuf,
}

/// The Windows build number (26100 is Windows 11 24H2); `None` on Linux or when it cannot be
/// read.
pub fn windows_build() -> Option<u32> {
    manage::windows_build()
}

/// Windows 11 24H2, the oldest Windows Alweice Hub runs on (the background core's
/// no-console manifest needs it).
pub const MIN_WINDOWS_BUILD: u32 = 26100;

/// Why this machine's OS is too old for Alweice Hub; `None` when it is not (Linux always).
pub fn os_too_old_message() -> Option<String> {
    let build = windows_build()?;
    (build < MIN_WINDOWS_BUILD).then(|| {
        format!(
            "Alweice Hub needs Windows 11 24H2 (build {MIN_WINDOWS_BUILD}) or later; this machine \
             is build {build}"
        )
    })
}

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

    // --- Processes ---

    /// When process `pid` was created, in milliseconds since 1970-01-01 (Windows:
    /// `GetProcessTimes`; Linux: field 22 of `/proc/<pid>/stat` plus the boot time). `None` when
    /// there is no such running process. Two calls for the same process give the same value.
    fn process_started_at(&self, pid: u32) -> Option<u64>;

    /// Whether process `pid` exists and has not exited (a Linux zombie has exited).
    fn is_alive(&self, pid: u32) -> bool;

    /// Ends process `pid` at once (Windows `TerminateProcess`, Linux `SIGKILL`). Checks
    /// nothing: the caller makes sure it is the right process. A process that is already gone
    /// is not an error.
    fn terminate(&self, pid: u32) -> io::Result<()>;

    /// Starts `exe args` in the background and returns its pid: in folder `cwd`, with this
    /// process's environment minus `env_remove`, stdin, stdout and stderr on the null device and
    /// no other handle or fd inherited, so a caller's pipe closes when the caller exits.
    /// Windows: no console, a new process group, out of this process's job when the job allows
    /// it. Linux: a new session (`setsid`).
    fn spawn_detached(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32>;

    /// `spawn_detached`, out of reach of the systemd user service this process may run in, so
    /// stopping that service does not end it.
    ///
    /// - Linux with `under_service` (the caller runs in the core's user service): runs
    ///   `systemd-run --user --scope --collect --quiet -- <exe> <args>` with `spawn_detached`.
    ///   systemd-run makes a scope of its own under the user manager and then becomes `exe`
    ///   itself, so the pid returned is `exe`'s. No `systemd-run` on PATH fails here; one that
    ///   starts and then fails (no user manager to talk to) is not noticed here, which is the
    ///   caller's to find out.
    /// - Linux without `under_service`, and Windows: `spawn_detached` as it is.
    fn spawn_outside_service(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
        under_service: bool,
    ) -> io::Result<u32>;

    /// `spawn_detached` for a caller in a terminal of the Hub ([`pty`]): the program does not
    /// belong to that terminal, so it stays when the terminal ends. `beside` is the Hub's
    /// process id.
    ///
    /// - Windows: a terminal's job lets nothing leave, so the program is started as a child of
    ///   `beside` and is in the jobs of that one instead. It has no stdin, stdout and stderr.
    ///   Fails when `beside` has exited or may not be used.
    /// - Linux: `spawn_detached` as it is; a new session is out of the terminal.
    fn spawn_beside(
        &self,
        beside: u32,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32>;

    /// Whether this process ends when the session that started it ends. Windows: it is in a
    /// job (`IsProcessInJob`) whose limits hold `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and neither
    /// `JOB_OBJECT_LIMIT_BREAKAWAY_OK` nor `JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK` (an SSH
    /// session's job, which `spawn_detached` could not leave); false when any call fails. Being
    /// in a job alone says nothing: Explorer, the Task Scheduler and some terminals put
    /// programs in jobs that let them go. Linux: false.
    fn bound_to_session(&self) -> bool;

    // --- Windows login start: a value under the current user's Run key ---

    /// Whether login start is a Run value here (Windows: true; Linux: false).
    fn has_run_values(&self) -> bool;

    /// The command of Run value `name`; `None` when there is none. Linux: unsupported.
    fn run_value_get(&self, name: &str) -> io::Result<Option<String>>;

    /// Creates or replaces Run value `name`. Linux: unsupported.
    fn run_value_set(&self, name: &str, command: &str) -> io::Result<()>;

    /// Removes Run value `name`; one that does not exist is not an error. Linux: unsupported.
    fn run_value_remove(&self, name: &str) -> io::Result<()>;

    /// Whether the user disabled Run value `name` in Task Manager's Startup tab. Linux: false.
    fn run_value_disabled_in_task_manager(&self, name: &str) -> bool;

    /// Clears what Task Manager's Startup tab keeps for Run value `name` (its
    /// `StartupApprovedRun` value), so the Run value counts as enabled again. Nothing there is
    /// not an error. Linux: nothing to do.
    fn run_value_enable_in_task_manager(&self, name: &str) -> io::Result<()>;

    // --- Linux: systemd user services (`<name>.service`) ---

    /// Whether this user has a systemd user manager (`systemctl --user show-environment`
    /// succeeds). Windows: false.
    fn user_services_available(&self) -> bool;

    /// Writes the unit file (`$XDG_CONFIG_HOME/systemd/user/<name>.service`, otherwise under
    /// `~/.config`) and reloads the user manager. Windows: unsupported.
    fn write_user_unit(&self, name: &str, contents: &str) -> io::Result<()>;

    /// Whether the unit file exists. Windows: false.
    fn user_unit_exists(&self, name: &str) -> bool;

    fn enable_user_unit(&self, name: &str) -> io::Result<()>;

    fn disable_user_unit(&self, name: &str) -> io::Result<()>;

    /// `systemctl --user is-enabled` succeeds. Windows: false.
    fn user_unit_enabled(&self, name: &str) -> bool;

    fn start_user_unit(&self, name: &str) -> io::Result<()>;

    /// Asks the user manager to stop the unit and returns without waiting.
    fn stop_user_unit_no_block(&self, name: &str) -> io::Result<()>;

    /// Deletes the unit file and reloads the user manager; a missing file is fine. Windows:
    /// nothing to do.
    fn remove_user_unit(&self, name: &str) -> io::Result<()>;

    // --- Linux: linger (the user manager runs without a login session) ---

    /// `loginctl --no-ask-password enable-linger <user>` (never prompts for a password); `Ok`
    /// only when linger is on afterwards. Windows: unsupported.
    fn enable_linger_no_ask(&self, user: &str) -> io::Result<()>;

    /// Whether `/var/lib/systemd/linger/<user>` exists. Windows: false.
    fn linger_enabled(&self, user: &str) -> bool;

    /// Whether linger is on, asked without a user manager to talk to: `loginctl show-user
    /// <user> -p Linger --value` (5 s at most). `Some(true)` when it succeeds and prints `yes`;
    /// `Some(false)` for any other answer, a non-zero exit or a timeout; `None` when there is
    /// no `loginctl` (no systemd). Windows: `None`.
    fn linger_without_user_bus(&self, user: &str) -> Option<bool>;

    /// The effective user's name from the password database. Windows: unsupported.
    fn current_user_name(&self) -> io::Result<String>;

    /// The name this computer goes by on its network, without a domain.
    fn computer_name(&self) -> io::Result<String>;

    // --- The user's PATH, for terminals opened from now on ---

    /// Adds `bin` to the user's PATH; `Ok(true)` when something was added now, `Ok(false)` when
    /// it was all there. Windows: appended to `HKCU\Environment\<names.path_value>` when no
    /// entry equals it (ignoring case and a trailing `\`), keeping the value's type
    /// (`REG_EXPAND_SZ` when the value is new), then `WM_SETTINGCHANGE` is broadcast. Linux:
    /// writes `<data_dir>/env` and a marked line in the shell start files under `names.home`.
    fn user_path_add(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> io::Result<bool>;

    /// Undoes `user_path_add`: Windows removes only the entries equal to `bin` (and the value
    /// when nothing is left); Linux deletes only the marked lines and `env`. Nothing to remove
    /// is not an error.
    fn user_path_remove(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> io::Result<()>;

    /// Whether `user_path_add` has nothing left to add.
    fn user_path_contains(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> bool;

    // --- Deleting the running executable ---

    /// Whether a running executable's file can be deleted (Linux: true; Windows: false).
    fn can_delete_running_exe(&self) -> bool;

    /// Windows: copies this executable to `%TEMP%\alweice-hub-cleanup-<pid>.exe` and returns
    /// that path, for a process that deletes the installed one after this one exits. The copy
    /// cannot delete itself while it runs; the next cleanup removes it
    /// (`remove_old_cleanup_copies`). Linux: unsupported.
    fn copy_self_to_temp(&self) -> io::Result<PathBuf>;

    /// Windows: deletes the earlier cleanup copies in `%TEMP%`: every
    /// `alweice-hub-cleanup-<pid>.exe` whose `<pid>`, the process that made it, has exited
    /// (one made but not started yet is left), except the name this process's own copy would
    /// have. One still running cannot be deleted and is left. Never fails. Linux: does nothing.
    fn remove_old_cleanup_copies(&self);

    // --- What to tell the user about the above (the CLI only prints these) ---

    /// After `enable_linger_no_ask` failed.
    fn linger_failed_message(&self, user: &str) -> String {
        format!(
            "Could not turn on linger: Alweice Hub starts when you log in and stops when you log \
             out. To keep it running, run: sudo loginctl enable-linger {user}"
        )
    }

    /// The `status` line when login start is on and linger is off.
    fn linger_off_message(&self, user: &str) -> String {
        format!(
            "Linger is off: it starts when you log in and stops when you log out. Run: sudo \
             loginctl enable-linger {user}"
        )
    }

    /// After `install`, where nothing can start the core at login.
    fn no_autostart_message(&self) -> &'static str {
        "This machine will not start Alweice Hub automatically."
    }

    /// After `uninstall`, where linger exists (Linux).
    fn linger_left_message(&self, user: &str) -> String {
        format!("Linger was left as it is. To turn it off: loginctl disable-linger {user}")
    }

    /// Turning login start on where `user_services_available` is false.
    fn no_user_services_message(&self) -> &'static str {
        "This machine has no systemd user service; Alweice Hub will not start automatically."
    }

    /// Turning login start off where the unit file exists but the user manager cannot be
    /// reached from this session.
    fn user_services_unreachable_message(&self) -> &'static str {
        "Cannot reach the systemd user service from this session, so login start was not \
         turned off. Run this again from a login session (or with XDG_RUNTIME_DIR set)."
    }

    /// Turning login start on when the data folder's path holds `$`.
    fn dollar_in_path_message(&self) -> &'static str {
        "The data folder path contains \"$\", which systemd cannot run reliably. Use a folder \
         without \"$\"."
    }
}

/// One argument of a systemd `ExecStart=` line: in double quotes, with `\` and `"` escaped by a
/// backslash, and `%` (a specifier) and `$` (a variable) doubled. systemd does not document
/// that `$$` is undone in the program path itself, so callers refuse a program path holding `$`
/// instead of relying on this.
pub fn systemd_quote_exec(arg: &str) -> String {
    let escaped = arg
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

/// Whether this process has a console window (Windows `GetConsoleWindow`); always false on
/// Linux.
pub fn has_console_window() -> bool {
    manage::has_console_window()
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

    fn process_started_at(&self, pid: u32) -> Option<u64> {
        manage::process_started_at(pid)
    }

    fn is_alive(&self, pid: u32) -> bool {
        manage::is_alive(pid)
    }

    fn terminate(&self, pid: u32) -> io::Result<()> {
        manage::terminate(pid)
    }

    fn spawn_detached(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32> {
        manage::spawn_detached(exe, args, cwd, env_remove)
    }

    fn spawn_outside_service(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
        under_service: bool,
    ) -> io::Result<u32> {
        manage::spawn_outside_service(exe, args, cwd, env_remove, under_service)
    }

    fn spawn_beside(
        &self,
        beside: u32,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32> {
        manage::spawn_beside(beside, exe, args, cwd, env_remove)
    }

    fn bound_to_session(&self) -> bool {
        manage::bound_to_session()
    }

    fn has_run_values(&self) -> bool {
        manage::HAS_RUN_VALUES
    }

    fn run_value_get(&self, name: &str) -> io::Result<Option<String>> {
        manage::run_value_get(name)
    }

    fn run_value_set(&self, name: &str, command: &str) -> io::Result<()> {
        manage::run_value_set(name, command)
    }

    fn run_value_remove(&self, name: &str) -> io::Result<()> {
        manage::run_value_remove(name)
    }

    fn run_value_disabled_in_task_manager(&self, name: &str) -> bool {
        manage::run_value_disabled_in_task_manager(name)
    }

    fn run_value_enable_in_task_manager(&self, name: &str) -> io::Result<()> {
        manage::run_value_enable_in_task_manager(name)
    }

    fn user_services_available(&self) -> bool {
        manage::user_services_available()
    }

    fn write_user_unit(&self, name: &str, contents: &str) -> io::Result<()> {
        manage::write_user_unit(&self.home_dir()?, name, contents)
    }

    fn user_unit_exists(&self, name: &str) -> bool {
        self.home_dir()
            .is_ok_and(|home| manage::user_unit_exists(&home, name))
    }

    fn enable_user_unit(&self, name: &str) -> io::Result<()> {
        manage::enable_user_unit(name)
    }

    fn disable_user_unit(&self, name: &str) -> io::Result<()> {
        manage::disable_user_unit(name)
    }

    fn user_unit_enabled(&self, name: &str) -> bool {
        manage::user_unit_enabled(name)
    }

    fn start_user_unit(&self, name: &str) -> io::Result<()> {
        manage::start_user_unit(name)
    }

    fn stop_user_unit_no_block(&self, name: &str) -> io::Result<()> {
        manage::stop_user_unit_no_block(name)
    }

    fn remove_user_unit(&self, name: &str) -> io::Result<()> {
        manage::remove_user_unit(&self.home_dir()?, name)
    }

    fn enable_linger_no_ask(&self, user: &str) -> io::Result<()> {
        manage::enable_linger_no_ask(user)
    }

    fn linger_enabled(&self, user: &str) -> bool {
        manage::linger_enabled(user)
    }

    fn linger_without_user_bus(&self, user: &str) -> Option<bool> {
        manage::linger_without_user_bus(user)
    }

    fn current_user_name(&self) -> io::Result<String> {
        manage::current_user_name()
    }

    fn computer_name(&self) -> io::Result<String> {
        manage::computer_name()
    }

    fn user_path_add(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> io::Result<bool> {
        manage::user_path_add(bin, data_dir, names)
    }

    fn user_path_remove(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> io::Result<()> {
        manage::user_path_remove(bin, data_dir, names)
    }

    fn user_path_contains(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> bool {
        manage::user_path_contains(bin, data_dir, names)
    }

    fn can_delete_running_exe(&self) -> bool {
        manage::CAN_DELETE_RUNNING_EXE
    }

    fn copy_self_to_temp(&self) -> io::Result<PathBuf> {
        manage::copy_self_to_temp()
    }

    fn remove_old_cleanup_copies(&self) {
        manage::remove_old_cleanup_copies()
    }
}

pub fn native() -> Arc<dyn Platform> {
    Arc::new(NativePlatform)
}

/// OS checks for the tests of other crates, so they need no OS-specific code of their own.
#[cfg(any(test, feature = "fake"))]
pub mod testing {
    use std::collections::BTreeMap;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// `None` when the file's permissions are what `write_private_file` sets, otherwise what
    /// differs.
    pub fn private_file_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::private_file_problem(path)
    }

    /// `None` when the folder's permissions are what `create_private_dir` sets.
    pub fn private_dir_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::private_dir_problem(path)
    }

    /// `None` when the folder is set up as `create_trash_dir` leaves it (permissions, and the
    /// hidden attribute on Windows), otherwise what differs.
    pub fn trash_dir_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::trash_dir_problem(path)
    }

    /// Sends the process what Ctrl+C in its terminal would. `Ok(false)` where a test cannot do
    /// that (Windows: the process does not share the test's console).
    pub fn interrupt(pid: u32) -> io::Result<bool> {
        crate::os::check::interrupt(pid)
    }

    /// Puts into `dir` an executable called `name` (Windows: `name.cmd`; Linux: a shell script)
    /// whose first line of output is `output`. `output` must be plain text: letters, digits,
    /// spaces, dots, parentheses and `@`.
    pub fn write_fake_cli(dir: &Path, name: &str, output: &str) -> io::Result<std::path::PathBuf> {
        crate::os::check::write_fake_cli(dir, name, output)
    }

    /// Puts into `dir` an executable called `name` (Windows: `name.cmd`, a batch file run by
    /// `cmd.exe` alone; Linux: a `/bin/sh` script) that prints `stderr` and a line end to
    /// stderr and exits with `exit_code` at once: it reads no stdin and keeps no recording.
    /// For a fake that has to answer quickly on a busy machine, where starting PowerShell (what
    /// [`write_recording_cli`] does on Windows) can take seconds. `stderr` must be plain text:
    /// letters, digits, spaces and `.,:/()-_'`; anything else is `InvalidInput`.
    pub fn write_failing_cli(
        dir: &Path,
        name: &str,
        stderr: &str,
        exit_code: i32,
    ) -> io::Result<PathBuf> {
        let plain = |c: char| c.is_ascii_alphanumeric() || " .,:/()-_'".contains(c);
        if stderr.is_empty() || !stderr.chars().all(plain) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not plain text: {stderr:?}"),
            ));
        }
        crate::os::check::write_failing_cli(dir, name, stderr, exit_code)
    }

    /// What a fake CLI made by [`write_recording_cli`] does.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct CliScript {
        /// Printed to stdout, in order, as soon as it starts.
        pub stdout: Vec<String>,
        /// Printed to stdout after `stdout`, without a line end, and flushed: what a program
        /// that asks for something shows. Empty prints nothing.
        pub prompt: String,
        /// Printed to stderr, in order, as soon as it starts.
        pub stderr: Vec<String>,
        /// For each line read from stdin: the first rule whose `.0` the line contains prints
        /// each line of its `.1`, with every `{{key}}` filled in from the line read (see
        /// [`write_recording_cli`]). No rule matching prints nothing; a rule can match any
        /// number of times.
        pub replies: Vec<(String, Vec<String>)>,
        /// As `replies`, printed to stderr. A line can match a rule of each.
        pub err_replies: Vec<(String, Vec<String>)>,
        /// For each line read from stdin: the first rule whose `.0` the line contains ends the
        /// CLI with exit code `.1`, once the line's `replies` and `err_replies` are printed.
        pub exits: Vec<(String, i32)>,
        /// A line of `stdout`, `stderr`, `replies` or `err_replies` that contains `.0` (as
        /// written here, its `{{key}}`s not filled in) is printed only once the file `.1`
        /// exists. After 30 seconds without it the CLI exits with [`WAIT_FAILED`] instead.
        pub waits: Vec<(String, PathBuf)>,
        /// The exit code once stdin reaches its end.
        pub exit_code: i32,
        /// Starts, before anything else is printed, a grandchild that sleeps 60 seconds, in
        /// its own process group (Windows: its Job), with its output going elsewhere; its pid
        /// is recorded ([`Recording::grandchild_pid`]).
        pub grandchild: bool,
        /// At the end of stdin, sleeps 60 seconds before exiting with `exit_code`.
        pub stay_after_eof: bool,
    }

    /// The exit code of a fake CLI that gave up waiting for a file ([`CliScript::waits`]): one
    /// no script uses for an outcome of its own, so a test sees which of the two happened.
    pub const WAIT_FAILED: i32 = 97;

    const WAIT_LIMIT: Duration = Duration::from_secs(30);

    impl CliScript {
        pub(crate) fn waits_of<'a>(&'a self, line: &'a str) -> impl Iterator<Item = &'a Path> {
            self.waits
                .iter()
                .filter(move |(needle, _)| line.contains(needle.as_str()))
                .map(|(_, file)| file.as_path())
        }
    }

    /// What a fake CLI made by [`write_recording_cli`] was run with, and what it read.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Recording {
        pub args: Vec<String>,
        pub env: BTreeMap<String, String>,
        /// Its working folder, as that OS spells it (compare by what is in it, not by text).
        pub cwd: PathBuf,
        pub pid: u32,
        /// The lines read from stdin so far (without line ends), in order.
        pub stdin: Vec<String>,
        /// The grandchild [`CliScript::grandchild`] started; `None` without one.
        pub grandchild_pid: Option<u32>,
    }

    /// Puts into `dir` a fake agent CLI called `name` and returns the path to run (Windows:
    /// `name.cmd`, which runs `name.ps1` with Windows PowerShell; Linux: a `/bin/sh` script).
    /// For tests of code that talks to a CLI over stdin and stdout, one JSON line at a time.
    ///
    /// When run, it first records its arguments, environment, working folder and pid (read them
    /// with [`read_recording`]), prints `script.stdout`, `script.prompt` (without a line end)
    /// and `script.stderr`, then reads stdin a line at a time: each line is added to the
    /// recording, answered as `script.replies` (stdout) and `script.err_replies` (stderr) say,
    /// and ends the CLI when `script.exits` says so. Everything printed is flushed at once. At
    /// the end of stdin it exits with `script.exit_code` (60 seconds later with
    /// `script.stay_after_eof`). A line in `script.waits` is held back until its file exists.
    /// With `script.grandchild` it first starts a grandchild and records its pid. Text is UTF-8
    /// and printed as it is, control characters too.
    ///
    /// `{{key}}` in a reply is replaced with the JSON text of the value of `key` at the top
    /// level of the line read, taken as a JSON object: an integer as it is, a string that needs
    /// no escaping in quotes. It becomes `null` when the line is not a JSON object, has no such
    /// key, or the value is anything else. (The Linux script finds the key without checking the
    /// rest of the line is valid JSON.)
    pub fn write_recording_cli(dir: &Path, name: &str, script: &CliScript) -> io::Result<PathBuf> {
        write_recording_cli_waiting(dir, name, script, WAIT_LIMIT)
    }

    /// [`write_recording_cli`] with another limit on the wait for a file of
    /// [`CliScript::waits`], for the test of that limit.
    pub fn write_recording_cli_waiting(
        dir: &Path,
        name: &str,
        script: &CliScript,
        wait_limit: Duration,
    ) -> io::Result<PathBuf> {
        crate::os::check::write_recording_cli(dir, name, script, wait_limit)
    }

    /// The recording of the latest run of `cli` (a path [`write_recording_cli`] returned).
    /// `NotFound` when it has never run. Can be read while it still runs.
    pub fn read_recording(cli: &Path) -> io::Result<Recording> {
        parse_recording(&std::fs::read(recording_path(cli))?)
    }

    /// When a [`StateRule`] is looked at.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum When {
        /// At the start, when the arguments are exactly these.
        Args(Vec<String>),
        /// For each line read from stdin ([`StateRule::reads_stdin`]) that contains every one of
        /// these.
        Line(Vec<String>),
    }

    /// Something a [`StateRule`] does to the disk. Folders above the target are made.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Change {
        Write(PathBuf, String),
        /// A file, or a folder with all in it; one that is not there is fine.
        Remove(PathBuf),
        /// A file, or a folder with all in it, in place of what is at `to`.
        Copy {
            from: PathBuf,
            to: PathBuf,
        },
    }

    /// One thing a fake CLI made by [`write_state_cli`] can be asked, and what it does then.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StateRule {
        pub when: When,
        /// The rule is only for when all of these are there...
        pub exists: Vec<PathBuf>,
        /// ...and none of these.
        pub missing: Vec<PathBuf>,
        /// Done first, in order.
        pub changes: Vec<Change>,
        /// Printed as it is, without a line end of its own. For a [`When::Line`] rule every
        /// `{{key}}` is filled in from the line, as [`write_recording_cli`] does.
        pub stdout: String,
        /// As `stdout`.
        pub stderr: String,
        /// Sleeps 60 seconds after printing.
        pub hangs: bool,
        /// [`When::Args`] only: then answers the lines of stdin with the [`When::Line`] rules
        /// until stdin ends.
        pub reads_stdin: bool,
        /// [`When::Args`] only: the exit code at the end.
        pub exit_code: i32,
    }

    impl StateRule {
        /// A rule for these arguments that does nothing and exits with 0.
        pub fn args(args: &[&str]) -> StateRule {
            StateRule::new(When::Args(args.iter().map(|a| a.to_string()).collect()))
        }

        /// A rule for a line that contains all of `parts`, which does nothing.
        pub fn line(parts: &[&str]) -> StateRule {
            StateRule::new(When::Line(parts.iter().map(|p| p.to_string()).collect()))
        }

        fn new(when: When) -> StateRule {
            StateRule {
                when,
                exists: Vec::new(),
                missing: Vec::new(),
                changes: Vec::new(),
                stdout: String::new(),
                stderr: String::new(),
                hangs: false,
                reads_stdin: false,
                exit_code: 0,
            }
        }
    }

    /// The exit code of a fake CLI run with arguments no [`StateRule`] is for; it prints
    /// `no rule for these arguments` to stderr.
    pub const NO_RULE: i32 = 96;

    /// Puts into `dir` a fake CLI called `name` whose answers depend on what is on the disk, and
    /// returns the path to run (as [`write_recording_cli`]). What one run changes, the next one
    /// sees. The first of `rules` that fits is followed; a line of stdin none fits is skipped.
    /// Every run is recorded: see [`read_runs`]. Writing the CLI again keeps the recordings.
    pub fn write_state_cli(dir: &Path, name: &str, rules: &[StateRule]) -> io::Result<PathBuf> {
        crate::os::check::write_state_cli(dir, name, rules)
    }

    /// Every run of `cli` (a path [`write_state_cli`] returned) so far, in order; empty when it
    /// has never run.
    pub fn read_runs(cli: &Path) -> io::Result<Vec<Recording>> {
        let mut runs = Vec::new();
        loop {
            let mut file = recording_path(cli).into_os_string();
            file.push(format!(".{}", runs.len() + 1));
            match std::fs::read(PathBuf::from(file)) {
                Ok(bytes) => runs.push(parse_recording(&bytes)?),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(runs),
                Err(e) => return Err(e),
            }
        }
    }

    /// `path` as text for a script.
    pub(crate) fn script_path(path: &Path) -> io::Result<&str> {
        path.to_str()
            .ok_or_else(|| io::Error::other(format!("{} is not valid Unicode", path.display())))
    }

    /// Where the fake CLI at `cli` keeps its recording: next to it, its name plus `.rec`.
    pub(crate) fn recording_path(cli: &Path) -> PathBuf {
        let mut path = cli.as_os_str().to_owned();
        path.push(".rec");
        PathBuf::from(path)
    }

    /// A piece of a reply line: text as it is, or a `{{key}}` to fill in.
    #[derive(Debug, PartialEq, Eq)]
    pub(crate) enum Part<'a> {
        Text(&'a str),
        Field(&'a str),
    }

    /// `line` split into text and `{{key}}` pieces. A `{{` with no `}}` after it is text.
    pub(crate) fn template(line: &str) -> Vec<Part<'_>> {
        let mut parts = Vec::new();
        let mut rest = line;
        while let Some(start) = rest.find("{{") {
            let Some(len) = rest[start + 2..].find("}}") else {
                break;
            };
            if start > 0 {
                parts.push(Part::Text(&rest[..start]));
            }
            parts.push(Part::Field(&rest[start + 2..start + 2 + len]));
            rest = &rest[start + 2 + len + 2..];
        }
        if !rest.is_empty() {
            parts.push(Part::Text(rest));
        }
        parts
    }

    /// The recording is a list of NUL-terminated fields: `arg`, `cwd`, `pid` and `stdin` each
    /// followed by one value; `env` followed by `NAME=value` fields up to `endenv`. A field
    /// without its NUL (still being written) is left out.
    fn parse_pid(value: &str) -> io::Result<u32> {
        value
            .trim()
            .parse()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("pid {value:?}")))
    }

    fn parse_recording(bytes: &[u8]) -> io::Result<Recording> {
        let text = String::from_utf8_lossy(bytes);
        let mut fields: Vec<&str> = text.split('\0').collect();
        fields.pop();
        let mut fields = fields.into_iter();
        let mut rec = Recording {
            args: Vec::new(),
            env: BTreeMap::new(),
            cwd: PathBuf::new(),
            pid: 0,
            stdin: Vec::new(),
            grandchild_pid: None,
        };
        while let Some(tag) = fields.next() {
            if tag == "env" {
                for entry in fields.by_ref() {
                    if entry == "endenv" {
                        break;
                    }
                    // Windows has names such as `=C:`, so the `=` is looked for after the first
                    // character.
                    if let Some(i) = entry.get(1..).and_then(|s| s.find('=')) {
                        rec.env
                            .insert(entry[..i + 1].to_string(), entry[i + 2..].to_string());
                    }
                }
                continue;
            }
            let Some(value) = fields.next() else { break };
            match tag {
                "arg" => rec.args.push(value.to_string()),
                "cwd" => rec.cwd = PathBuf::from(value),
                "pid" => rec.pid = parse_pid(value)?,
                "grandchild" => rec.grandchild_pid = Some(parse_pid(value)?),
                "stdin" => rec.stdin.push(value.to_string()),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unknown field {tag:?} in the recording"),
                    ));
                }
            }
        }
        Ok(rec)
    }

    /// Windows: marks Run value `name` as disabled (or enabled) in Task Manager's Startup tab.
    /// Linux: unsupported.
    pub fn set_startup_approved(name: &str, disabled: bool) -> io::Result<()> {
        crate::manage::set_startup_approved(name, disabled)
    }

    /// Windows: removes what `set_startup_approved` wrote. Linux: nothing to do.
    pub fn remove_startup_approved(name: &str) -> io::Result<()> {
        crate::manage::remove_startup_approved(name)
    }

    /// Linux: deletes the user unit file `<name>.service` and reloads the user manager.
    /// Windows: nothing to do.
    pub fn remove_user_unit(name: &str) -> io::Result<()> {
        use crate::Platform;
        crate::manage::remove_user_unit(&crate::NativePlatform.home_dir()?, name)
    }

    /// Windows: the text and whether it is `REG_EXPAND_SZ` (else `REG_SZ`) of
    /// `HKCU\Environment\<name>`, without expanding it; `None` when missing. Linux: unsupported.
    pub fn env_value(name: &str) -> io::Result<Option<(String, bool)>> {
        crate::manage::env_value(name)
    }

    /// Windows: writes `HKCU\Environment\<name>` (`REG_EXPAND_SZ` when `expand`, else
    /// `REG_SZ`), without broadcasting. Linux: unsupported.
    pub fn set_env_value(name: &str, text: &str, expand: bool) -> io::Result<()> {
        crate::manage::set_env_value(name, text, expand)
    }

    /// Windows: removes `HKCU\Environment\<name>`; missing is fine. Linux: nothing to do.
    pub fn remove_env_value(name: &str) -> io::Result<()> {
        crate::manage::remove_env_value(name)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn template_splits_fields_out() {
            assert_eq!(
                template("{\"id\":{{id}},\"r\":{{request_id}}}"),
                vec![
                    Part::Text("{\"id\":"),
                    Part::Field("id"),
                    Part::Text(",\"r\":"),
                    Part::Field("request_id"),
                    Part::Text("}"),
                ]
            );
            assert_eq!(template("no {{ end"), vec![Part::Text("no {{ end")]);
            assert_eq!(template(""), vec![]);
        }

        #[test]
        fn recording_is_parsed_and_a_partial_field_left_out() {
            let bytes = b"arg\0a b\0arg\0--x\0cwd\0/tmp/w\0pid\x0042\0\
                env\0A=1\0=C:=C:\\\0B=x=y\0endenv\0stdin\0hi\0stdin\0hal";
            let rec = parse_recording(bytes).unwrap();
            assert_eq!(rec.args, ["a b", "--x"]);
            assert_eq!(rec.cwd, PathBuf::from("/tmp/w"));
            assert_eq!(rec.pid, 42);
            assert_eq!(rec.env["A"], "1");
            assert_eq!(rec.env["=C:"], "C:\\");
            assert_eq!(rec.env["B"], "x=y");
            assert_eq!(rec.stdin, ["hi"]);
        }
    }
}
