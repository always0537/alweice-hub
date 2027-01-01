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
#[cfg(feature = "process")]
pub mod script;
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

pub const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

pub fn find_executable(name: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    os::find_executable(name, path_env?)
}

pub fn release_asset_name() -> Option<&'static str> {
    os::release_asset_name(std::env::consts::ARCH)
}

pub fn make_executable(path: &Path) -> io::Result<()> {
    os::make_executable(path)
}

/// `ERROR_SHARING_VIOLATION` (32) has no `ErrorKind` of its own; on Linux 32 is `EPIPE`.
pub fn is_file_in_use(error: &io::Error) -> bool {
    os::is_file_in_use(error)
}

/// Windows refuses for a moment while a virus scanner or a program just ended has the file open.
const TRIES: u32 = 20;
const TRY_AGAIN: Duration = Duration::from_millis(100);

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

pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    os::rename_no_replace(from, to)
}

#[derive(Debug, Clone, Copy)]
pub struct ReplacePaths<'a> {
    pub temp: &'a Path,
    pub aside: &'a Path,
    pub copy: &'a Path,
    pub far_copy: &'a Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replaced {
    Done,
    Changed,
}

pub fn replace_contents(
    target: &Path,
    content: &[u8],
    paths: &ReplacePaths<'_>,
    unchanged: &dyn Fn() -> bool,
) -> io::Result<Replaced> {
    contents::replace_contents(target, content, paths, unchanged)
}

/// Windows makes a symbolic link only with Developer Mode or for an administrator.
pub fn copy_link(link: &Path, to: &Path) -> io::Result<()> {
    os::copy_link(link, to)
}

pub fn unix_mode(meta: &std::fs::Metadata) -> Option<u32> {
    os::unix_mode(meta)
}

pub fn set_unix_mode(path: &Path, mode: u32) -> io::Result<()> {
    os::set_unix_mode(path, mode)
}

/// The mode is set as the file is made: before a later chmod someone could open it.
pub fn create_new_with_mode(path: &Path, mode: u32) -> io::Result<std::fs::File> {
    os::create_new_with_mode(path, mode)
}

pub fn set_modified(path: &Path, ms: i64) -> io::Result<()> {
    let time = if ms >= 0 {
        std::time::UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())
    } else {
        std::time::UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    };
    os::set_modified(path, time)
}

pub fn make_link(target: &str, at: &Path) -> io::Result<()> {
    os::make_link(target, at)
}

pub fn run_version(path: &Path, timeout: Duration) -> Option<String> {
    process::first_line(os::version_command(path)?, timeout)
}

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

/// Linux kills the child when the *thread* that started it ends: never call this inside
/// `spawn_blocking`, whose idle threads exit after a few seconds.
#[cfg(feature = "process")]
pub fn spawn_grouped_tied(
    mut cmd: tokio::process::Command,
) -> io::Result<(tokio::process::Child, ProcessGroup)> {
    os::tie_to_parent(cmd.as_std_mut());
    spawn_grouped(cmd)
}

pub fn system_openssh_dir() -> Option<PathBuf> {
    os::system_openssh_dir()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    Windows,
    Linux,
}

pub fn host_os() -> HostOs {
    os::HOST_OS
}

/// Dropping it does not end the processes on Linux; on Windows closing the Job does.
#[cfg(feature = "process")]
pub struct ProcessGroup(os::ProcessGroup);

#[cfg(feature = "process")]
impl ProcessGroup {
    pub fn kill(&self) {
        self.0.kill();
    }

    pub fn release(self) {
        self.0.release();
    }
}

pub fn normalize_dir(raw: &str, home: &Path) -> Result<PathBuf, NotAbsolute> {
    paths::normalize(raw, &home.to_string_lossy(), os::PATH_STYLE).map(PathBuf::from)
}

pub fn same_variable(a: &str, b: &str) -> bool {
    os::same_variable(a, b)
}

pub fn dir_key(normalized: &Path) -> String {
    paths::key(&normalized.to_string_lossy(), os::PATH_STYLE)
}

pub fn fs_roots() -> Vec<PathBuf> {
    os::fs_roots()
}

pub fn has_hidden_attribute(meta: &std::fs::Metadata) -> bool {
    os::has_hidden_attribute(meta)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub id: String,
    pub root: PathBuf,
}

pub fn volume_of(path: &Path) -> io::Result<Volume> {
    os::volume_of(path)
}

/// The name can be guessed: a link at `path` could be another user's, to get the trash.
/// On Windows an item moved in keeps its own ACL.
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

pub const NO_HOME_MESSAGE: &str = "Cannot find the home folder.";

pub type ShutdownFuture = Pin<Box<dyn Future<Output = io::Result<()>> + Send + 'static>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsNames {
    pub path_value: String,
    pub home: PathBuf,
}

pub fn windows_build() -> Option<u32> {
    manage::windows_build()
}

/// Windows 11 24H2: the background core's no-console manifest needs it.
pub const MIN_WINDOWS_BUILD: u32 = 26100;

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
    fn home_dir(&self) -> io::Result<PathBuf>;

    fn create_private_dir(&self, path: &Path) -> io::Result<()>;

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;

    fn wait_for_shutdown(&self) -> ShutdownFuture;

    fn process_started_at(&self, pid: u32) -> Option<u64>;

    fn is_alive(&self, pid: u32) -> bool;

    fn terminate(&self, pid: u32) -> io::Result<()>;

    fn spawn_detached(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32>;

    /// Linux: a `systemd-run` that starts and then fails (no user manager) is not noticed here.
    fn spawn_outside_service(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
        under_service: bool,
    ) -> io::Result<u32>;

    /// Windows: a program in a terminal of the Hub cannot start one outside that terminal's job,
    /// except as a child of a process that is outside, `beside`.
    fn spawn_beside(
        &self,
        beside: u32,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32>;

    fn bound_to_session(&self) -> bool;

    fn has_run_values(&self) -> bool;

    fn run_value_get(&self, name: &str) -> io::Result<Option<String>>;

    fn run_value_set(&self, name: &str, command: &str) -> io::Result<()>;

    fn run_value_remove(&self, name: &str) -> io::Result<()>;

    fn run_value_disabled_in_task_manager(&self, name: &str) -> bool;

    fn run_value_enable_in_task_manager(&self, name: &str) -> io::Result<()>;

    fn user_services_available(&self) -> bool;

    fn write_user_unit(&self, name: &str, contents: &str) -> io::Result<()>;

    fn user_unit_exists(&self, name: &str) -> bool;

    fn enable_user_unit(&self, name: &str) -> io::Result<()>;

    fn disable_user_unit(&self, name: &str) -> io::Result<()>;

    fn user_unit_enabled(&self, name: &str) -> bool;

    fn start_user_unit(&self, name: &str) -> io::Result<()>;

    fn stop_user_unit_no_block(&self, name: &str) -> io::Result<()>;

    fn remove_user_unit(&self, name: &str) -> io::Result<()>;

    fn enable_linger_no_ask(&self, user: &str) -> io::Result<()>;

    fn linger_enabled(&self, user: &str) -> bool;

    fn linger_without_user_bus(&self, user: &str) -> Option<bool>;

    fn current_user_name(&self) -> io::Result<String>;

    fn computer_name(&self) -> io::Result<String>;

    fn user_path_add(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> io::Result<bool>;

    fn user_path_remove(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> io::Result<()>;

    fn user_path_contains(&self, bin: &Path, data_dir: &Path, names: &OsNames) -> bool;

    fn can_delete_running_exe(&self) -> bool;

    fn copy_self_to_temp(&self) -> io::Result<PathBuf>;

    fn remove_old_cleanup_copies(&self);

    fn linger_failed_message(&self, user: &str) -> String {
        format!(
            "Could not turn on linger: Alweice Hub starts when you log in and stops when you log \
             out. To keep it running, run: sudo loginctl enable-linger {user}"
        )
    }

    fn linger_off_message(&self, user: &str) -> String {
        format!(
            "Linger is off: it starts when you log in and stops when you log out. Run: sudo \
             loginctl enable-linger {user}"
        )
    }

    fn no_autostart_message(&self) -> &'static str {
        "This machine will not start Alweice Hub automatically."
    }

    fn linger_left_message(&self, user: &str) -> String {
        format!("Linger was left as it is. To turn it off: loginctl disable-linger {user}")
    }

    fn no_user_services_message(&self) -> &'static str {
        "This machine has no systemd user service; Alweice Hub will not start automatically."
    }

    fn user_services_unreachable_message(&self) -> &'static str {
        "Cannot reach the systemd user service from this session, so login start was not \
         turned off. Run this again from a login session (or with XDG_RUNTIME_DIR set)."
    }

    fn dollar_in_path_message(&self) -> &'static str {
        "The data folder path contains \"$\", which systemd cannot run reliably. Use a folder \
         without \"$\"."
    }
}

/// systemd reads `%` as a specifier and `$` as a variable, so both are doubled. It does not
/// document that `$$` is undone in the program path, so callers refuse a path holding `$`.
pub fn systemd_quote_exec(arg: &str) -> String {
    let escaped = arg
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

pub fn has_console_window() -> bool {
    manage::has_console_window()
}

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

#[cfg(any(test, feature = "fake"))]
pub mod testing {
    use std::collections::BTreeMap;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    pub fn private_file_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::private_file_problem(path)
    }

    pub fn private_dir_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::private_dir_problem(path)
    }

    pub fn trash_dir_problem(path: &Path) -> io::Result<Option<String>> {
        crate::os::check::trash_dir_problem(path)
    }

    pub fn interrupt(pid: u32) -> io::Result<bool> {
        crate::os::check::interrupt(pid)
    }

    pub fn write_fake_cli(dir: &Path, name: &str, output: &str) -> io::Result<std::path::PathBuf> {
        crate::os::check::write_fake_cli(dir, name, output)
    }

    /// Without PowerShell, which can take seconds to start on a busy machine.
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

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct CliScript {
        pub stdout: Vec<String>,
        pub prompt: String,
        pub stderr: Vec<String>,
        pub replies: Vec<(String, Vec<String>)>,
        pub err_replies: Vec<(String, Vec<String>)>,
        pub exits: Vec<(String, i32)>,
        pub waits: Vec<(String, PathBuf)>,
        pub exit_code: i32,
        pub grandchild: bool,
        pub stay_after_eof: bool,
    }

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

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Recording {
        pub args: Vec<String>,
        pub env: BTreeMap<String, String>,
        pub cwd: PathBuf,
        pub pid: u32,
        pub stdin: Vec<String>,
        pub grandchild_pid: Option<u32>,
    }

    pub fn write_recording_cli(dir: &Path, name: &str, script: &CliScript) -> io::Result<PathBuf> {
        write_recording_cli_waiting(dir, name, script, WAIT_LIMIT)
    }

    pub fn write_recording_cli_waiting(
        dir: &Path,
        name: &str,
        script: &CliScript,
        wait_limit: Duration,
    ) -> io::Result<PathBuf> {
        crate::os::check::write_recording_cli(dir, name, script, wait_limit)
    }

    pub fn read_recording(cli: &Path) -> io::Result<Recording> {
        parse_recording(&std::fs::read(recording_path(cli))?)
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum When {
        Args(Vec<String>),
        Line(Vec<String>),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Change {
        Write(PathBuf, String),
        Remove(PathBuf),
        Copy { from: PathBuf, to: PathBuf },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StateRule {
        pub when: When,
        pub exists: Vec<PathBuf>,
        pub missing: Vec<PathBuf>,
        pub changes: Vec<Change>,
        pub stdout: String,
        pub stderr: String,
        pub hangs: bool,
        pub reads_stdin: bool,
        pub exit_code: i32,
    }

    impl StateRule {
        pub fn args(args: &[&str]) -> StateRule {
            StateRule::new(When::Args(args.iter().map(|a| a.to_string()).collect()))
        }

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

    pub const NO_RULE: i32 = 96;

    pub fn write_state_cli(dir: &Path, name: &str, rules: &[StateRule]) -> io::Result<PathBuf> {
        crate::os::check::write_state_cli(dir, name, rules)
    }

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

    pub(crate) fn script_path(path: &Path) -> io::Result<&str> {
        path.to_str()
            .ok_or_else(|| io::Error::other(format!("{} is not valid Unicode", path.display())))
    }

    pub(crate) fn recording_path(cli: &Path) -> PathBuf {
        let mut path = cli.as_os_str().to_owned();
        path.push(".rec");
        PathBuf::from(path)
    }

    #[derive(Debug, PartialEq, Eq)]
    pub(crate) enum Part<'a> {
        Text(&'a str),
        Field(&'a str),
    }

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
                    // Windows has names such as `=C:`.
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

    pub fn set_startup_approved(name: &str, disabled: bool) -> io::Result<()> {
        crate::manage::set_startup_approved(name, disabled)
    }

    pub fn remove_startup_approved(name: &str) -> io::Result<()> {
        crate::manage::remove_startup_approved(name)
    }

    pub fn remove_user_unit(name: &str) -> io::Result<()> {
        use crate::Platform;
        crate::manage::remove_user_unit(&crate::NativePlatform.home_dir()?, name)
    }

    pub fn env_value(name: &str) -> io::Result<Option<(String, bool)>> {
        crate::manage::env_value(name)
    }

    pub fn set_env_value(name: &str, text: &str, expand: bool) -> io::Result<()> {
        crate::manage::set_env_value(name, text, expand)
    }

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

#[cfg(test)]
mod tests;
