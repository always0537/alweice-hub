//! `alweice-hub serve`: the core in the foreground. `start` and login start run it too, in the
//! background, with `--data-dir`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};

use hub_client::release::{self, ReleaseError, Sha256Sums};
use hub_client::version::Version;
use hub_core::clock::SystemClock;
use hub_core::self_update::{Release, StartFailure, UpdateResult, Updater};
use hub_core::server::TestHooks;
use hub_core::startup::{self, ServeOptions, StartError};
use hub_platform::Platform;

use crate::autostart::Ctx;
use crate::update_result::{self, NotStarted};
use crate::{manage, paths, update_check};

/// The core's own update, through the installed executable's `update --background` and the
/// result file it leaves. All the deciding is in `update_check` and `update_result`; this only
/// turns their answers into the core's types.
struct InstalledUpdater {
    platform: Arc<dyn Platform>,
    data_dir: PathBuf,
    /// Held while checksums are downloaded: machines of one version ask for the same files.
    asking: Mutex<()>,
}

impl InstalledUpdater {
    /// A config.json that cannot be read counts as the check being off.
    fn check_is_on(&self) -> bool {
        hub_core::config::load(&self.data_dir).is_ok_and(|c| c.update_check)
    }
}

/// The signed checksums of the releases remote machines run (PRD-59), a folder per version.
const RELEASE_SUMS_DIR: &str = "release-sums";

impl Updater for InstalledUpdater {
    fn latest(&self) -> Option<String> {
        update_check::known_latest(self.check_is_on(), &self.data_dir)
    }

    fn check(&self) {
        // A test build without `.test-latest-url` has nowhere to ask, as in `run`.
        if self.check_is_on() && hub_client::release::latest_url().is_some() {
            update_check::check(&self.data_dir, |msg| {
                hub_core::log::Log::new(&self.data_dir).error(msg)
            });
        }
    }

    fn is_newer(&self, a: &str, b: &str) -> bool {
        update_check::is_newer(a, b)
    }

    fn start(&self) -> Result<(), StartFailure> {
        // Always the installed one with fixed arguments. HUB_DATA_DIR is set because a core
        // started by systemd only has `--data-dir`, and `update` would otherwise update the
        // default data folder.
        let output = Command::new(paths::installed_exe(&self.data_dir))
            .arg("update")
            .arg("--background")
            .env("HUB_DATA_DIR", &self.data_dir)
            .stdin(Stdio::null())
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

    fn result(&self) -> Option<UpdateResult> {
        let file = self.data_dir.join(update_result::FILE);
        let ctx = Ctx::new(&*self.platform, self.data_dir.clone());
        let found = update_result::judge(
            || update_result::read(&file),
            |pid, started_at| manage::same_process(&ctx, pid, started_at),
        )?;
        Some(match found {
            update_result::UpdateResult::Running { .. } => UpdateResult::Running,
            update_result::UpdateResult::Done { from, to } => UpdateResult::Done { from, to },
            update_result::UpdateResult::UpToDate { version } => UpdateResult::UpToDate { version },
            update_result::UpdateResult::Failed(f) => UpdateResult::Failed {
                step: f.step,
                message: f.message,
                log: f.log,
                kept: f.kept,
                rollback_failed: f.rollback_failed,
            },
        })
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

/// What asking for a release's signed checksums tells: a release that is not there or not signed
/// by us holds a machine back, one that could not be asked only warns.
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

/// The `HUB_TEST_*` switches the core reads (test builds only).
#[cfg(feature = "test-hooks")]
fn hooks() -> TestHooks {
    TestHooks {
        hang: std::env::var_os("HUB_TEST_HANG").is_some_and(|v| !v.is_empty()),
        version: crate::version::reported(),
        session_script: std::env::var_os("HUB_TEST_SESSION_SCRIPT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        events_capacity: None,
        events_ping: std::env::var("HUB_TEST_EVENTS_PING_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .map(std::time::Duration::from_millis),
        git: std::env::var_os("HUB_TEST_GIT").map(PathBuf::from),
        folders_poll: None,
        watch_sweep: None,
        upload_idle: None,
        upload_throttle: std::env::var("HUB_TEST_UPLOAD_THROTTLE")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|rate| *rate > 0),
        job_item_delay: std::env::var("HUB_TEST_JOB_ITEM_DELAY_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .map(std::time::Duration::from_millis),
        transfer_item_delay: std::env::var("HUB_TEST_TRANSFER_ITEM_DELAY_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .map(std::time::Duration::from_millis),
        quota_idle: None,
        sign_in_limit: None,
        sign_in_keep: None,
        plugin_drivers: None,
        plugin_job_limit: None,
        plugin_settle_limit: None,
        plugin_sync: None,
        plugin_job_keep: None,
        quota_starts: None,
        quota_script: std::env::var_os("HUB_TEST_QUOTA_SCRIPT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        picture_save_fail: std::env::var_os("HUB_TEST_PICTURE_SAVE_FAIL").is_some_and(|v| v == "1"),
        lock_idle_secs: std::env::var("HUB_TEST_LOCK_IDLE_SECS")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|secs| *secs > 0),
        ssh_config: None,
        ssh_programs: None,
        remote_start_wait: None,
        install_base: std::env::var("HUB_TEST_INSTALL_BASE")
            .ok()
            .filter(|v| !v.is_empty()),
        add_hub_id: None,
        add_hold: None,
        relay_grace: None,
        relay_pong_timeout: None,
        mail_wait: None,
        request_wait: None,
        carry_on_hold: None,
    }
}

#[cfg(not(feature = "test-hooks"))]
fn hooks() -> TestHooks {
    TestHooks::default()
}

/// `HUB_TEST_REPORT_CONSOLE=<file>`: writes `console=<true|false>` there, so a test can see
/// whether Windows gave the core a console window.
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

/// Says why the start failed, on stderr and in `logs/core.log`, and picks the exit code (3:
/// starting again would fail the same way).
fn start_failed(data_dir: &Path, err: &StartError) -> ExitCode {
    eprintln!("{err}");
    startup::log_start_failure(data_dir, err);
    ExitCode::from(err.exit_code())
}

/// `<exe>.test-bump-db` (test builds): upgrades `hub.db` as a new version would, records one
/// version more and fails with 1, so the version before it cannot open the database any more.
/// A database that is already newer (systemd starting it again) ends with 3, which systemd does
/// not restart.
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
    // Only the agent routes need it; with HUB_DATA_DIR set the core runs without one.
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
        };
        // Listen for Ctrl+C before core.json exists and the address is printed.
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
        // A test build without `.test-latest-url` has nowhere to ask, so it does not check.
        if running.update_check() && hub_client::release::latest_url().is_some() {
            let log_dir = data_dir.clone();
            update_check::spawn(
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
