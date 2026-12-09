//! `alweice-hub update` against a fake, signed Release: who may run it, the lock, the latest
//! version, the version check, download and verification failures, and (Linux) the hand-off to
//! the new version's `install --update`.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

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
fn update_download_failure_leaves_everything() {
    let s = Setup::published();
    s.server.not_found(NEW, update_env::asset());
    let before = s.snapshot();
    let out = s.update();
    assert_step_failure(&s, &out, "download");
    assert_failed_untouched(&s, &out, &before);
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

/// `0.0.1` installed with the core running, pointed at `e.server` and `signer`'s key.
fn install_for_update(e: &common::install_env::Env, signer: &TestSigner) {
    let port = common::free_port().to_string();
    e.install(&e.downloaded("0.0.1", false), &["--port", &port]);
    update_env::point_at(&e.exe(), &e.server, signer);
}

/// Step 7 after a real swap: no `bin/*.old` is left (on Windows the cleanup process deletes
/// the old executable once `update` has exited), under the data folder's lock.
#[test]
#[ignore]
fn update_leaves_no_old_files() {
    use common::install_env::{self, Env};

    if !install_env::real_os() {
        return;
    }
    let e = Env::new();
    let signer = TestSigner::from_seed([1; 32]);
    install_for_update(&e, &signer);
    let out = e.run(&e.exe(), &["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    update_env::publish(&e.server, &signer, NEW, false, &[]);

    let out = e.run(&e.exe(), &["update"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let mut old = e.exe().into_os_string();
    old.push(".old");
    assert!(e.wait_gone(Path::new(&old)), "{old:?} is still there");
    assert_eq!(e.olds(), Vec::<String>::new());
    assert!(!e.bin().join("install.lock").exists());
}

/// A new version whose `install --update` fails (its core does not start): `update` ends with
/// the same exit code.
#[test]
#[ignore]
fn update_returns_the_new_install_failure() {
    use common::install_env::{self, Env};

    if !install_env::real_os() {
        return;
    }
    let e = Env::new();
    let signer = TestSigner::from_seed([1; 32]);
    install_for_update(&e, &signer);
    update_env::publish(
        &e.server,
        &signer,
        NEW,
        false,
        &[(&update_env::sidecar_asset("test-fail-serve"), b"")],
    );

    let out = e.run(&e.exe(), &["update"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
}
