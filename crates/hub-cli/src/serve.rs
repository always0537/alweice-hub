use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};

use hub_client::install_lock::{self, LockError};
use hub_client::release::{self, ReleaseError, Sha256Sums};
use hub_client::version::Version;
#[cfg(test)]
use hub_core::API_VERSION;
use hub_core::clock::SystemClock;
use hub_core::self_update::{
    AskedBy, Progress, Release, Stage, StartFailure, UpdateResult, Updater,
};
use hub_core::server::TestHooks;
use hub_core::startup::{self, ServeOptions, StartError};
use hub_platform::Platform;

use crate::autostart::Ctx;
use crate::update::{self, Order, Step};
use crate::update_result::{self, By, NotStarted};
use crate::web::remove_any;
use crate::{manage, paths, update_check};

struct InstalledUpdater {
    platform: Arc<dyn Platform>,
    data_dir: PathBuf,
    asking: Mutex<()>,
}

impl InstalledUpdater {
    fn check_is_on(&self) -> bool {
        hub_core::config::load(&self.data_dir).is_ok_and(|c| c.update_check)
    }

    fn check_at(&self, latest_url: Option<String>) {
        if let Some(url) = update_check::address(self.check_is_on(), latest_url) {
            update_check::check(&url, &self.data_dir, |msg| self.log_error(msg));
        }
    }

    fn log_error(&self, message: &str) {
        hub_core::log::Log::new(&self.data_dir).error(message);
    }

    fn background_command(&self, order: Order) -> Command {
        // A core started by systemd only has `--data-dir`; `update` would take the default folder.
        let mut cmd = Command::new(paths::installed_exe(&self.data_dir));
        cmd.args(["update", "--background"])
            .args(order.args())
            .env("HUB_DATA_DIR", &self.data_dir)
            .stdin(Stdio::null());
        cmd
    }

    fn run_in_background(&self, order: Order) -> Result<(), StartFailure> {
        let output = self
            .background_command(order)
            .output()
            .map_err(|e| StartFailure::Other(e.to_string()))?;
        update_result::background_ended(
            output.status.success(),
            &String::from_utf8_lossy(&output.stderr),
        )
        .map_err(|e| match e {
            NotStarted::Busy(m) => StartFailure::Busy(m),
            NotStarted::Other(m) => StartFailure::Other(m),
        })
    }
}

fn by_of(asked_by: AskedBy) -> By {
    match asked_by {
        AskedBy::Web => By::Web,
        AskedBy::Hub => By::Hub,
        AskedBy::Command => By::Command,
    }
}

fn asked_by(by: By) -> AskedBy {
    match by {
        By::Web => AskedBy::Web,
        By::Hub => AskedBy::Hub,
        By::Command => AskedBy::Command,
    }
}

fn stage_of(found: update_result::UpdateResult) -> Stage {
    use update_result::UpdateResult as Written;
    Stage::Ended(match found {
        Written::Running {
            preparing: true, ..
        } => return Stage::Preparing,
        Written::Running { .. } => return Stage::Installing,
        Written::Ready { to } => return Stage::Ready { to },
        Written::Done { from, to } => UpdateResult::Done { from, to },
        Written::UpToDate { version } => UpdateResult::UpToDate { version },
        Written::Failed(f) => UpdateResult::Failed {
            step: f.step,
            message: f.message,
            log: f.log,
            kept: f.kept,
            rollback_failed: f.rollback_failed,
        },
    })
}

const RELEASE_SUMS_DIR: &str = "release-sums";

impl Updater for InstalledUpdater {
    fn latest(&self) -> Option<String> {
        update_check::known_latest(self.check_is_on(), &self.data_dir)
    }

    fn check(&self) {
        self.check_at(release::latest_url());
    }

    fn is_newer(&self, a: &str, b: &str) -> bool {
        update_check::is_newer(a, b)
    }

    fn prepare(&self, by: AskedBy) -> Result<(), StartFailure> {
        let (step, by) = (Step::Prepare, by_of(by));
        self.run_in_background(Order { step, by })
    }

    fn install(&self, to: &str, by: AskedBy) -> Result<(), StartFailure> {
        let version = update::parse_version(to)
            .map_err(|e| StartFailure::Other(format!("{to} is not a version: {e}")))?;
        let (step, by) = (Step::Install(version), by_of(by));
        self.run_in_background(Order { step, by })
    }

    fn discard(&self) {
        let dir = update::ready_dir(&self.data_dir);
        if !dir.exists() {
            return;
        }
        let Ok(_held) = install_lock::acquire(&self.data_dir) else {
            return;
        };
        if let Err(e) = remove_any(&dir) {
            self.log_error(&format!("Couldn't remove {}: {e}", dir.display()));
        }
    }

    fn installing(&self) -> bool {
        match install_lock::acquire(&self.data_dir) {
            Ok(_) => false,
            Err(LockError::Busy) => true,
            Err(e) => {
                self.log_error(&format!("Couldn't tell whether an install runs: {e}"));
                false
            }
        }
    }

    fn result(&self) -> Option<Progress> {
        let file = self.data_dir.join(update_result::FILE);
        let ctx = Ctx::new(&*self.platform, self.data_dir.clone());
        let mut by = By::default();
        let mut was_preparing = false;
        let found = update_result::judge(
            || {
                let (asked_by, found) = update_result::read_with_by(&file);
                by = asked_by;
                was_preparing = found.is_preparing();
                found
            },
            |pid, started_at| manage::same_process(&ctx, pid, started_at),
        )?;
        let stage = match stage_of(found) {
            Stage::Ended(_) if was_preparing => Stage::PreparingCutOff,
            stage => stage,
        };
        let by = asked_by(by);
        Some(Progress { by, stage })
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(self.data_dir.join(update_result::FILE));
    }

    fn release(&self, version: &str) -> Release {
        let Some(key) = release::update_public_key() else {
            return Release::Off;
        };
        let Some(version) = Version::parse(version) else {
            return Release::NotReleased(format!("{version} is not a release's version"));
        };
        let _one = self.asking.lock().unwrap_or_else(|p| p.into_inner());
        let cache = self.data_dir.join(RELEASE_SUMS_DIR);
        let sums = release::base_url()
            .and_then(|base| release::release_sums_from(&base, Some(key), &version, &cache));
        release_of(sums)
    }
}

fn release_of(sums: Result<Sha256Sums, ReleaseError>) -> Release {
    match sums {
        Ok(sums) => Release::Hashes(release::executable_hashes(&sums)),
        Err(
            e @ (ReleaseError::Status { status: 404, .. }
            | ReleaseError::Signature(_)
            | ReleaseError::Sums(_)),
        ) => Release::NotReleased(e.to_string()),
        Err(e) => Release::Unavailable(e.to_string()),
    }
}

#[cfg(feature = "test-hooks")]
fn hooks() -> TestHooks {
    let mut hooks = TestHooks::default();
    let git = std::env::var_os("HUB_TEST_GIT").map(PathBuf::from);
    hooks.base.hang = std::env::var_os("HUB_TEST_HANG").is_some_and(|v| !v.is_empty());
    hooks.base.version = crate::version::reported();
    hooks.base.events_ping = std::env::var("HUB_TEST_EVENTS_PING_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(std::time::Duration::from_millis);
    hooks.base.lock_idle_secs = std::env::var("HUB_TEST_LOCK_IDLE_SECS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|secs| *secs > 0);
    hooks.files.upload_throttle = std::env::var("HUB_TEST_UPLOAD_THROTTLE")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|rate| *rate > 0);
    hooks.files.job_item_delay = std::env::var("HUB_TEST_JOB_ITEM_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(std::time::Duration::from_millis);
    hooks.sessions.session_script = std::env::var_os("HUB_TEST_SESSION_SCRIPT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    hooks.sessions.quota_script = std::env::var_os("HUB_TEST_QUOTA_SCRIPT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    hooks.sessions.picture_save_fail =
        std::env::var_os("HUB_TEST_PICTURE_SAVE_FAIL").is_some_and(|v| v == "1");
    hooks.sessions.git = git.clone();
    hooks.plugins.git = git;
    hooks.services.services = std::env::var_os("HUB_TEST_SERVICES")
        .filter(|v| !v.is_empty())
        .map(|path| {
            let json = std::fs::read(path).expect("HUB_TEST_SERVICES is a file");
            serde_json::from_slice(&json).expect("HUB_TEST_SERVICES holds services")
        });
    hooks.machines.install_base = std::env::var("HUB_TEST_INSTALL_BASE")
        .ok()
        .filter(|v| !v.is_empty());
    hooks.transfers.transfer_item_delay = std::env::var("HUB_TEST_TRANSFER_ITEM_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(std::time::Duration::from_millis);
    hooks
}

#[cfg(not(feature = "test-hooks"))]
fn hooks() -> TestHooks {
    TestHooks::default()
}

#[cfg(feature = "test-hooks")]
fn report_console() {
    if let Some(file) = std::env::var_os("HUB_TEST_REPORT_CONSOLE").filter(|v| !v.is_empty()) {
        let _ = std::fs::write(
            file,
            format!("console={}", hub_platform::has_console_window()),
        );
    }
}

#[cfg(not(feature = "test-hooks"))]
fn report_console() {}

fn start_failed(data_dir: &Path, err: &StartError) -> ExitCode {
    eprintln!("{err}");
    startup::log_start_failure(data_dir, err);
    ExitCode::from(err.exit_code())
}

#[cfg(feature = "test-hooks")]
fn bump_db(platform: &dyn hub_platform::Platform, data_dir: &Path) -> ExitCode {
    use hub_core::store::{self, StoreError};
    if let Err(e) = platform.create_private_dir(data_dir) {
        eprintln!("serve fails on purpose (test-bump-db): {e}");
        return ExitCode::FAILURE;
    }
    match store::bump_version_for_test(data_dir) {
        Ok(()) => {
            eprintln!("serve fails on purpose (test-bump-db next to the executable)");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("serve fails on purpose (test-bump-db): {e}");
            if matches!(e, StoreError::Newer) {
                ExitCode::from(startup::EXIT_DO_NOT_RESTART)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

pub fn run(port: Option<u16>, web_dir: Option<PathBuf>, data_dir: Option<PathBuf>) -> ExitCode {
    report_console();
    if crate::version::fail_serve() {
        eprintln!("serve fails on purpose (test-fail-serve next to the executable)");
        return ExitCode::FAILURE;
    }
    let platform = hub_platform::native();
    let data_dir = match paths::data_dir_or(&*platform, data_dir) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    #[cfg(feature = "test-hooks")]
    if crate::version::bump_db() {
        return bump_db(&*platform, &data_dir);
    }
    let home = paths::home_dir(&*platform).ok();
    let web_dir = web_dir.unwrap_or_else(paths::default_web_dir);
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Cannot start: {e}");
            hub_core::log::Log::new(&data_dir).error(&format!("Start failed: {e}"));
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let opts = ServeOptions {
            data_dir: data_dir.clone(),
            port,
            web_dir,
            home,
            search_path: paths::search_path(),
            hooks: hooks(),
            updater: Arc::new(InstalledUpdater {
                platform: platform.clone(),
                data_dir: data_dir.clone(),
                asking: Mutex::default(),
            }),
            pty: Arc::new(hub_platform::pty::Os),
            licenses: crate::licenses::LICENSES,
        };
        let shutdown = platform.wait_for_shutdown();
        let running = match startup::start(opts, &*platform, Arc::new(SystemClock)).await {
            Ok(r) => r,
            Err(e) => return start_failed(&data_dir, &e),
        };
        println!("Alweice Hub is running at {}", running.url());
        if !running.web_found() {
            println!(
                "Web app not found at {}; only the API is available.",
                running.web_dir().display()
            );
        }
        let latest_url = update_check::address(running.update_check(), release::latest_url());
        if let Some(latest_url) = latest_url {
            let log_dir = data_dir.clone();
            update_check::spawn(
                latest_url,
                data_dir.clone(),
                crate::version::check_delay().unwrap_or(update_check::DEFAULT_FIRST_DELAY),
                move |msg| hub_core::log::Log::new(&log_dir).error(msg),
            );
        }
        match running.run_until(shutdown).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        }
    })
}

#[cfg(test)]
mod tests;
