//! What the update the web app starts relies on, as processes: `install --update` recording a
//! refusal in the result file, and `update --background` (who may run it, the lock, the result
//! file it waits for).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use common::install_env::{Env, wait_lock_let_go};
use common::update_env;
use common::{DataDir, files_under, hub_at, installed_exe, put_installed, text};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;
use serde_json::{Value, json};

const OLD_RESULT: &str = r#"{"status":"done","from":"0.0.0","to":"0.0.1"}"#;

/// The result file, as JSON.
fn result(file: &Path) -> Value {
    let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// Every file under `bin/` with its bytes.
fn bin_snapshot(e: &Env) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = files_under(&e.bin())
        .into_iter()
        .map(|p| {
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect();
    files.sort();
    files
}

/// `0.0.1` installed (`bin/VERSION` too), nothing running.
fn installed_0_0_1(e: &Env) {
    put_installed(&e.data(), Some("0.0.1"));
    fs::write(e.bin().join("VERSION"), "0.0.1\n").unwrap();
}

/// An older version's `install --update` refuses before it changes anything, and says why in the
/// result file.
#[test]
fn an_install_that_refuses_records_why() {
    let e = Env::new();
    installed_0_0_1(&e);
    let before = bin_snapshot(&e);
    let file = e.data().join("update-result.json");
    let older = e.downloaded("0.0.0", false);
    let mut cmd = e.cmd(
        &older,
        &[
            "install",
            "--update",
            "--result-file",
            file.to_str().unwrap(),
        ],
    );
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    let message = "Alweice Hub 0.0.1 is installed, which is newer than 0.0.0. To install an older \
                   version, run alweice-hub uninstall --purge first.";
    assert_eq!(text(&out.stderr).trim_end(), message);
    assert_eq!(
        result(&file),
        json!({
            "status": "failed",
            "step": null,
            "message": message,
            "log": null,
            "kept": null,
            "rollbackFailed": false,
        })
    );
    assert_eq!(bin_snapshot(&e), before);
}

/// `0.0.1` installed in a plain data folder, pointed at a fake Release that publishes `0.0.1`,
/// with an old result file.
struct Setup {
    data: DataDir,
    installed: PathBuf,
    server: FakeRelease,
}

impl Setup {
    fn new() -> Setup {
        let data = DataDir::new();
        let d = data.path();
        let installed = put_installed(&d, Some("0.0.1"));
        fs::write(d.join("bin").join("VERSION"), "0.0.1\n").unwrap();
        let signer = TestSigner::from_seed([1; 32]);
        let server = FakeRelease::start();
        update_env::point_at(&installed, &server, &signer);
        update_env::publish(&server, &signer, "0.0.1", false, &[]);
        fs::write(d.join("update-result.json"), OLD_RESULT).unwrap();
        Setup {
            data,
            installed,
            server,
        }
    }

    fn d(&self) -> PathBuf {
        self.data.path()
    }

    fn result_file(&self) -> PathBuf {
        self.d().join("update-result.json")
    }

    /// `update --background` run as `exe`, without systemd.
    fn background_as(&self, exe: &Path) -> Output {
        hub_at(exe, &self.d(), &["update", "--background"])
            .env("HUB_TEST_RELEASE_BASE", self.server.base())
            .env("HUB_TEST_NO_SYSTEMD", "1")
            .output()
            .unwrap()
    }

    /// Waits up to 30 s for the result file to say `up_to_date`; what it says last.
    fn wait_up_to_date(&self) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let found = fs::read_to_string(self.result_file())
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .unwrap_or(Value::Null);
            if found["status"] == "up_to_date" || Instant::now() > deadline {
                return found;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits until the update that ran in the background has let go of the lock (it does when
    /// it ends), so the data folder can be removed.
    fn wait_update_ended(&self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(lock) = hub_client::install_lock::acquire(&self.d()) {
                drop(lock);
                wait_lock_let_go(&self.d().join("install.lock"));
                return;
            }
            assert!(Instant::now() < deadline, "the update still holds the lock");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The update starts apart, writes `running` and then its result; the parent prints the first
/// thing it found, never the old result.
#[test]
fn background_starts_the_update_and_prints_its_first_result() {
    let s = Setup::new();
    let out = s.background_as(&s.installed);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let first: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert!(
        first["status"] == "running" || first["status"] == "up_to_date",
        "{first}"
    );
    let last = s.wait_up_to_date();
    s.wait_update_ended();
    assert_eq!(last, json!({"status":"up_to_date","version":"0.0.1"}));
    if first["status"] == "running" {
        assert!(first["pid"].as_u64().is_some(), "{first}");
        assert!(first["startedAt"].as_u64().is_some(), "{first}");
    }
}

#[test]
fn background_is_refused_while_the_lock_is_held() {
    let s = Setup::new();
    let _lock = hub_client::install_lock::acquire(&s.d()).unwrap();
    let out = s.background_as(&s.installed);
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert_eq!(
        text(&out.stderr).trim_end(),
        "Another install or uninstall is running. Try again when it finishes."
    );
    assert!(text(&out.stdout).is_empty());
    assert_eq!(fs::read_to_string(s.result_file()).unwrap(), OLD_RESULT);
    assert!(s.server.requests().is_empty());
}

#[test]
fn background_runs_only_from_the_installed_executable() {
    let s = Setup::new();
    let out = s.background_as(Path::new(env!("CARGO_BIN_EXE_alweice-hub")));
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert_eq!(
        text(&out.stderr).trim_end(),
        format!(
            "Run the installed alweice-hub instead: {}",
            installed_exe(&s.d()).display()
        )
    );
    assert_eq!(fs::read_to_string(s.result_file()).unwrap(), OLD_RESULT);
    assert!(!s.d().join("install.lock").exists());

    let d = DataDir::new();
    let out = common::hub(&d.path(), &["update", "--background"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert_eq!(
        text(&out.stderr).trim_end(),
        "Alweice Hub is not installed. Install it with the command in the README: \
         https://github.com/always0537/alweice-hub#install"
    );
    assert!(!d.path().exists());
}
