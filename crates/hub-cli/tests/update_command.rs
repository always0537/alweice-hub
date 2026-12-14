//! `alweice-hub update` against a fake, signed Release: who may run it, the lock, the latest
//! version, the version check, download and verification failures, and (Linux) the hand-off to
//! the new version's `install --update`; with `--result-file`, what it writes there.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use common::install_env::wait_lock_let_go;
use common::update_env::{self, ARCHIVE};
use common::{DataDir, files_under, hub_at, installed_exe, put_installed, sidecar, text};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;

const NEW: &str = "0.0.2";
const KEY_HINT: &str = "If the signing key was changed recently, run the install command again.";

/// An install of `0.0.1` (`bin/VERSION`, a fake `hub.db`) pointed at a fake Release and the
/// key of `TestSigner::from_seed([1; 32])`.
struct Setup {
    data: DataDir,
    installed: PathBuf,
    server: FakeRelease,
    signer: TestSigner,
}

impl Setup {
    fn new() -> Setup {
        let data = DataDir::new();
        let d = data.path();
        let installed = put_installed(&d, Some("0.0.1"));
        fs::write(d.join("bin").join("VERSION"), "0.0.1\n").unwrap();
        fs::write(d.join("hub.db"), b"not really a database").unwrap();
        let signer = TestSigner::from_seed([1; 32]);
        let server = FakeRelease::start();
        update_env::point_at(&installed, &server, &signer);
        Setup {
            data,
            installed,
            server,
            signer,
        }
    }

    /// `0.0.1` installed and `0.0.2` published (without the web app).
    fn published() -> Setup {
        let s = Setup::new();
        update_env::publish(&s.server, &s.signer, NEW, false, &[]);
        s
    }

    fn d(&self) -> PathBuf {
        self.data.path()
    }

    fn update_dir(&self) -> PathBuf {
        self.d().join("update")
    }

    fn log(&self) -> PathBuf {
        self.d().join("logs").join("core.log")
    }

    /// `update` run as `exe`, with the fake Release as the download base.
    fn update_as(&self, exe: &Path, args: &[&str]) -> Output {
        hub_at(exe, &self.d(), args)
            .env("HUB_TEST_RELEASE_BASE", self.server.base())
            .output()
            .unwrap()
    }

    /// `update` run by the installed executable.
    fn update(&self) -> Output {
        self.update_as(&self.installed, &["update"])
    }

    fn result_file(&self) -> PathBuf {
        self.d().join("update-result.json")
    }

    /// `update --result-file <data folder>/update-result.json` run by the installed executable,
    /// and what it left in the file.
    fn update_recorded(&self) -> (Output, Value) {
        let file = self.result_file();
        let out = self.update_as(
            &self.installed,
            &["update", "--result-file", file.to_str().unwrap()],
        );
        (out, result(&file))
    }

    /// Every file under `bin/` with its bytes, and `hub.db`'s bytes.
    fn snapshot(&self) -> Snapshot {
        snapshot(&self.d())
    }
}

/// Changes a fresh `Setup` before `update` runs.
type Prepare<'a> = &'a dyn Fn(&Setup);

type Snapshot = (Vec<(PathBuf, Vec<u8>)>, Vec<u8>);

fn snapshot(data: &Path) -> Snapshot {
    let mut files: Vec<(PathBuf, Vec<u8>)> = files_under(&data.join("bin"))
        .into_iter()
        .map(|p| {
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect();
    files.sort();
    (files, fs::read(data.join("hub.db")).unwrap())
}

/// The result file, as JSON.
fn result(file: &Path) -> Value {
    let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn stderr_line(out: &Output) -> String {
    text(&out.stderr).trim_end_matches(['\r', '\n']).to_string()
}

/// Exit code 1, `update/` gone, `bin/` and `hub.db` as `before`.
fn assert_failed_untouched(s: &Setup, out: &Output, before: &Snapshot) {
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert!(!s.update_dir().exists());
    assert_eq!(&s.snapshot(), before);
}

/// The stderr of a failed step 5: `Update failed at <step>: … . Log: <log>`, one line.
fn assert_step_failure(s: &Setup, out: &Output, step: &str) {
    let err = stderr_line(out);
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.starts_with(&format!("Update failed at {step}: ")),
        "{err}"
    );
    assert!(
        err.ends_with(&format!(". Log: {}", s.log().display())),
        "{err}"
    );
}

#[test]
fn update_is_listed_and_takes_no_options() {
    let d = DataDir::new();
    let out = common::hub(&d.path(), &["--help"]).output().unwrap();
    assert!(out.status.success());
    let help = text(&out.stdout);
    assert!(
        help.lines().any(|l| l.trim_start().starts_with("update ")),
        "{help}"
    );

    let out = common::hub(&d.path(), &["update", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = text(&out.stdout);
    let options: Vec<&str> = help
        .lines()
        .map(str::trim_start)
        .filter(|l| l.contains("--"))
        .collect();
    assert_eq!(options.len(), 1, "{help}");
    assert!(options[0].starts_with("-h, --help"), "{help}");
}

#[test]
fn update_takes_no_arguments() {
    let s = Setup::published();
    let out = s.update_as(&s.installed, &["update", "--port", "1"]);
    assert_eq!(out.status.code(), Some(2), "stderr: {}", text(&out.stderr));
    assert!(!s.update_dir().exists());
    assert!(s.server.requests().is_empty());
}

#[test]
fn update_without_an_install_says_so() {
    let d = DataDir::new();
    let out = common::hub(&d.path(), &["update"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr_line(&out),
        "Alweice Hub is not installed. Install it with the command in the README: \
         https://github.com/always0537/alweice-hub#install"
    );
    assert!(!d.path().exists());
}

#[test]
fn update_from_another_executable_is_refused() {
    let s = Setup::published();
    let out = s.update_as(Path::new(env!("CARGO_BIN_EXE_alweice-hub")), &["update"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr_line(&out),
        format!(
            "Run the installed alweice-hub instead: {}",
            installed_exe(&s.d()).display()
        )
    );
    assert!(!s.d().join("install.lock").exists());
    assert!(!s.update_dir().exists());
    assert!(s.server.requests().is_empty());
}

#[test]
fn update_is_refused_while_the_lock_is_held() {
    let s = Setup::published();
    let before = s.snapshot();
    let _lock = hub_client::install_lock::acquire(&s.d()).unwrap();
    let out = s.update();
    assert_eq!(
        stderr_line(&out),
        "Another install or uninstall is running. Try again when it finishes."
    );
    assert_failed_untouched(&s, &out, &before);
    assert!(s.server.requests().is_empty());
}

#[test]
fn update_without_a_latest_version_fails() {
    // No latest.json on the server.
    let s = Setup::new();
    let before = s.snapshot();
    let out = s.update();
    assert!(
        stderr_line(&out).starts_with("Could not check for a new version: "),
        "{}",
        text(&out.stderr)
    );
    assert_failed_untouched(&s, &out, &before);

    // No .test-latest-url next to the installed executable.
    let s = Setup::published();
    fs::remove_file(sidecar(&s.installed, "test-latest-url")).unwrap();
    let before = s.snapshot();
    let out = s.update();
    assert!(
        stderr_line(&out).starts_with("Could not check for a new version: "),
        "{}",
        text(&out.stderr)
    );
    assert_failed_untouched(&s, &out, &before);
}

#[test]
fn update_without_a_valid_bin_version_fails() {
    for content in [None, Some("not-a-version")] {
        let s = Setup::published();
        let file = s.d().join("bin").join("VERSION");
        match content {
            None => fs::remove_file(&file).unwrap(),
            Some(c) => fs::write(&file, c).unwrap(),
        }
        let before = s.snapshot();
        let out = s.update();
        assert_eq!(
            stderr_line(&out),
            "bin/VERSION is missing; run the install command again."
        );
        assert_failed_untouched(&s, &out, &before);
    }
}

#[test]
fn update_does_nothing_when_not_behind() {
    for (installed, expected) in [
        ("0.0.2", "Alweice Hub 0.0.2 is up to date."),
        (
            "0.0.3",
            "Alweice Hub 0.0.3 is newer than the latest release 0.0.2; nothing to do.",
        ),
    ] {
        let s = Setup::published();
        fs::write(s.d().join("bin").join("VERSION"), format!("{installed}\n")).unwrap();
        let before = s.snapshot();
        let out = s.update();
        assert_eq!(out.status.code(), Some(0), "stderr: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout).trim_end_matches(['\r', '\n']), expected);
        assert_eq!(s.server.requests(), vec!["/latest.json".to_string()]);
        assert!(!s.update_dir().exists());
        assert_eq!(s.snapshot(), before);
    }
}

#[test]
fn update_checksum_mismatch_fails_at_verify() {
    let s = Setup::published();
    s.server.put(NEW, update_env::asset(), b"other");
    let before = s.snapshot();
    let out = s.update();
    assert_step_failure(&s, &out, "verify");
    assert_failed_untouched(&s, &out, &before);
}

#[test]
fn update_signature_problems_fail_with_the_key_hint() {
    let other_key = |s: &Setup| {
        update_env::publish(&s.server, &TestSigner::from_seed([2; 32]), NEW, false, &[]);
    };
    let no_sig = |s: &Setup| {
        update_env::publish(&s.server, &s.signer, NEW, false, &[]);
        s.server.not_found(NEW, "SHA256SUMS.sig");
    };
    let bad_sig = |s: &Setup| {
        update_env::publish(&s.server, &s.signer, NEW, false, &[]);
        s.server.put(NEW, "SHA256SUMS.sig", b"not base64\n");
    };
    let cases: [(Prepare, &str); 3] = [
        (
            &other_key,
            "The signature in SHA256SUMS.sig does not match SHA256SUMS",
        ),
        (&no_sig, "The release has no SHA256SUMS.sig"),
        (&bad_sig, "SHA256SUMS.sig is not a valid signature"),
    ];
    for (prepare, message) in cases {
        let s = Setup::new();
        prepare(&s);
        let before = s.snapshot();
        let out = s.update();
        let err = stderr_line(&out);
        let lines: Vec<&str> = err.lines().collect();
        assert_eq!(lines.len(), 2, "{err}");
        assert!(lines[0].starts_with("Update failed at verify: "), "{err}");
        assert!(lines[0].contains(message), "{err}");
        assert!(
            lines[0].ends_with(&format!(". Log: {}", s.log().display())),
            "{err}"
        );
        assert_eq!(lines[1], KEY_HINT);
        assert_failed_untouched(&s, &out, &before);
        let asset_path = format!("/v{NEW}/{}", update_env::asset());
        assert!(
            !s.server.requests().contains(&asset_path),
            "{:?}",
            s.server.requests()
        );
    }
}

#[test]
fn update_with_the_web_app_needs_its_archive() {
    let s = Setup::new();
    update_env::publish(&s.server, &s.signer, NEW, true, &[]);
    s.server.not_found(NEW, ARCHIVE);
    let web = s.d().join("bin").join("alweice-web");
    fs::create_dir_all(&web).unwrap();
    fs::write(web.join("index.html"), "<!doctype html>").unwrap();
    fs::write(web.join("version.txt"), "0.0.1\n").unwrap();
    let before = s.snapshot();
    let out = s.update();
    assert_step_failure(&s, &out, "download");
    assert_failed_untouched(&s, &out, &before);
    assert!(
        s.server.requests().contains(&format!("/v{NEW}/{ARCHIVE}")),
        "{:?}\nstderr: {}",
        s.server.requests(),
        text(&out.stderr)
    );
}

#[test]
fn update_removes_a_leftover_update_folder() {
    let s = Setup::published();
    fs::create_dir_all(s.update_dir()).unwrap();
    fs::write(s.update_dir().join("stale"), "left over").unwrap();
    s.server.not_found(NEW, update_env::asset());
    let before = s.snapshot();
    let out = s.update();
    assert_step_failure(&s, &out, "download");
    assert_failed_untouched(&s, &out, &before);
}

/// The whole hand-off on Linux: the new `install --update` swaps itself and the web app in. Both
/// platforms, a running core and a failing new version are PRD03-S9's tests.
#[cfg(unix)]
#[test]
fn update_hands_off_to_the_new_install() {
    use common::install_env::Env;

    let e = Env::new();
    let signer = TestSigner::from_seed([1; 32]);
    put_installed(&e.data(), Some("0.0.1"));
    fs::write(e.bin().join("VERSION"), "0.0.1\n").unwrap();
    update_env::point_at(&e.exe(), &e.server, &signer);
    let web = e.bin().join("alweice-web");
    fs::create_dir_all(&web).unwrap();
    fs::write(web.join("index.html"), "<!doctype html>").unwrap();
    fs::write(web.join("version.txt"), "0.0.1\n").unwrap();
    update_env::publish(&e.server, &signer, NEW, true, &[]);

    let mut cmd = e.cmd(&e.exe(), &["update"]);
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = cmd.output().unwrap();
    let stdout = text(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {stdout}\nstderr: {}",
        text(&out.stderr)
    );
    assert!(
        stdout.contains("Updated Alweice Hub from 0.0.1 to 0.0.2."),
        "{stdout}"
    );
    assert_eq!(e.installed_version(), NEW);
    assert_eq!(
        fs::read_to_string(web.join("version.txt")).unwrap().trim(),
        NEW
    );
    let archive = format!("/v{NEW}/{ARCHIVE}");
    assert_eq!(
        e.server
            .requests()
            .iter()
            .filter(|r| **r == archive)
            .count(),
        1,
        "{:?}",
        e.server.requests()
    );
    assert!(!e.data().join("update").exists());
    assert_eq!(e.olds(), Vec::<String>::new());
}

/// `cleanup --wait <pid> <bin/<file>>`, as `update` starts it on Windows: deleted under the data
/// folder's `install.lock`, never one made in `bin/`; refused while an install holds the lock;
/// done when the file is already gone.
#[test]
fn cleanup_of_a_file_in_bin_waits_for_the_folder_lock() {
    use std::process::Stdio;

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let bin = data.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let old = bin.join("alweice-hub.exe.old");
    fs::write(&old, "x").unwrap();
    let held = hub_client::install_lock::acquire(&data).unwrap();
    let mut gone = common::exe()
        .arg("--version")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = gone.id().to_string();
    gone.wait().unwrap();
    let cleanup = || {
        common::exe()
            .args(["cleanup", "--wait", &pid])
            .arg(&old)
            .output()
            .unwrap()
    };

    // Held by an install: left alone.
    let out = cleanup();
    assert!(!out.status.success());
    assert!(old.exists());
    assert!(!bin.join("install.lock").exists());

    // Let go: deleted, and only the file.
    drop(held);
    wait_lock_let_go(&data.join("install.lock"));
    let out = cleanup();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(!old.exists());
    assert!(bin.is_dir());
    assert!(!bin.join("install.lock").exists());

    // Already gone: nothing to do.
    let out = cleanup();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(!bin.join("install.lock").exists());
}

/// Starts `update --result-file` and reads the file while the update waits for `latest.json`
/// from a server that never answers: `running`, with this very process's pid and creation time.
#[test]
fn update_records_running_first() {
    let s = Setup::published();
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    fs::write(
        sidecar(&s.installed, "test-latest-url"),
        format!("http://127.0.0.1:{port}/latest.json"),
    )
    .unwrap();
    let file = s.result_file();
    let mut child = hub_at(
        &s.installed,
        &s.d(),
        &["update", "--result-file", file.to_str().unwrap()],
    )
    .env("HUB_TEST_RELEASE_BASE", s.server.base())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let found = loop {
        if let Ok(text) = fs::read_to_string(&file)
            && let Ok(v) = serde_json::from_str::<Value>(&text)
        {
            break Some(v);
        }
        if Instant::now() > deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let started_at = hub_platform::native().process_started_at(child.id());
    let _ = child.kill();
    let _ = child.wait();
    let found = found.expect("no result file within 10 s");
    assert_eq!(found["status"], "running", "{found}");
    assert_eq!(
        found["pid"].as_u64(),
        Some(u64::from(child.id())),
        "{found}"
    );
    let recorded = found["startedAt"].as_u64().expect("startedAt");
    let started_at = started_at.expect("the update process is gone");
    assert!(
        recorded.abs_diff(started_at) <= 1000,
        "{recorded} vs {started_at}"
    );
    assert_eq!(found.as_object().unwrap().len(), 3, "{found}");
    drop(silent);
}

#[test]
fn update_records_up_to_date() {
    for (installed, published) in [("0.0.1", "0.0.1"), ("0.0.2", "0.0.1")] {
        let s = Setup::new();
        fs::write(s.d().join("bin").join("VERSION"), format!("{installed}\n")).unwrap();
        update_env::publish(&s.server, &s.signer, published, false, &[]);
        let (out, found) = s.update_recorded();
        assert_eq!(out.status.code(), Some(0), "stderr: {}", text(&out.stderr));
        assert!(text(&out.stderr).is_empty(), "{}", text(&out.stderr));
        let expected = if installed == published {
            format!("Alweice Hub {installed} is up to date.")
        } else {
            format!(
                "Alweice Hub {installed} is newer than the latest release {published}; nothing to do."
            )
        };
        assert_eq!(text(&out.stdout).trim_end_matches(['\r', '\n']), expected);
        assert_eq!(found, json!({"status":"up_to_date","version":installed}));
    }
}

#[test]
fn update_records_that_it_could_not_check() {
    let s = Setup::new();
    let (out, found) = s.update_recorded();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert_eq!(found["status"], "failed", "{found}");
    assert_eq!(found["step"], Value::Null, "{found}");
    let message = found["message"].as_str().unwrap();
    assert!(
        message.starts_with("Could not check for a new version: "),
        "{found}"
    );
    assert_eq!(message, stderr_line(&out));
    assert_eq!(found["log"], Value::Null, "{found}");
    assert_eq!(found["kept"], Value::Null, "{found}");
    assert_eq!(found["rollbackFailed"], false, "{found}");
}

/// A step that failed in `update` itself: its step, every line it printed, the log, nothing kept.
fn assert_step_recorded(s: &Setup, out: &Output, found: &Value, step: &str) {
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert_eq!(
        found,
        &json!({
            "status": "failed",
            "step": step,
            "message": stderr_line(out).replace("\r\n", "\n"),
            "log": s.log().display().to_string(),
            "kept": null,
            "rollbackFailed": false,
        })
    );
}

#[test]
fn update_records_a_failed_download() {
    let s = Setup::published();
    s.server.not_found(NEW, update_env::asset());
    let (out, found) = s.update_recorded();
    assert_step_failure(&s, &out, "download");
    assert_step_recorded(&s, &out, &found, "download");
}

#[test]
fn update_records_a_failed_verification() {
    let s = Setup::published();
    s.server.put(NEW, update_env::asset(), b"other");
    let (out, found) = s.update_recorded();
    assert_step_failure(&s, &out, "verify");
    assert_step_recorded(&s, &out, &found, "verify");

    let s = Setup::new();
    update_env::publish(&s.server, &TestSigner::from_seed([2; 32]), NEW, false, &[]);
    let (out, found) = s.update_recorded();
    assert_step_recorded(&s, &out, &found, "verify");
    let lines: Vec<&str> = found["message"].as_str().unwrap().lines().collect();
    assert_eq!(lines.len(), 2, "{found}");
    assert!(lines[0].starts_with("Update failed at verify: "), "{found}");
    assert_eq!(lines[1], KEY_HINT);
}

#[test]
fn update_records_that_the_lock_is_held() {
    let s = Setup::published();
    let _lock = hub_client::install_lock::acquire(&s.d()).unwrap();
    let (out, found) = s.update_recorded();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert_eq!(
        found,
        json!({
            "status": "failed",
            "step": null,
            "message": "Another install or uninstall is running. Try again when it finishes.",
            "log": null,
            "kept": null,
            "rollbackFailed": false,
        })
    );
}

/// A result file that cannot be written: said once on stderr, and the update goes on as without
/// one.
#[test]
fn update_goes_on_when_the_result_file_cannot_be_written() {
    let s = Setup::new();
    update_env::publish(&s.server, &s.signer, "0.0.1", false, &[]);
    let file = s.d().join("missing").join("update-result.json");
    let out = s.update_as(
        &s.installed,
        &["update", "--result-file", file.to_str().unwrap()],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).trim_end_matches(['\r', '\n']),
        "Alweice Hub 0.0.1 is up to date."
    );
    let err = stderr_line(&out);
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.contains("update-result") || err.contains(&file.display().to_string()),
        "{err}"
    );
    assert!(!file.exists());
}

/// The hand-off with `--result-file`: `done`, from the version before to the new one.
#[cfg(unix)]
#[test]
fn update_records_a_finished_hand_off() {
    use common::install_env::Env;

    let e = Env::new();
    let signer = TestSigner::from_seed([1; 32]);
    put_installed(&e.data(), Some("0.0.1"));
    fs::write(e.bin().join("VERSION"), "0.0.1\n").unwrap();
    update_env::point_at(&e.exe(), &e.server, &signer);
    update_env::publish(&e.server, &signer, NEW, false, &[]);

    let file = e.data().join("update-result.json");
    let mut cmd = e.cmd(
        &e.exe(),
        &["update", "--result-file", file.to_str().unwrap()],
    );
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(e.installed_version(), NEW);
    assert_eq!(
        result(&file),
        json!({"status":"done","from":"0.0.1","to":NEW})
    );
}
