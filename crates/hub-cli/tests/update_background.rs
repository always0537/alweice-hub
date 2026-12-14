//! What the update the web app starts relies on, as processes: `install --update` recording a
//! refusal in the result file, `update --background` (who may run it, the lock, the result file
//! it waits for), and `update --recover` (an update that was cut off, before or during the swap,
//! or that finished without cleaning up).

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

/// `update --recover` by the installed executable of `data`, with the temporary folder (where
/// Windows' copy goes) inside the test folder.
fn recover(data: &Path) -> Output {
    let temp = data.with_file_name("temp");
    fs::create_dir_all(&temp).unwrap();
    hub_at(&installed_exe(data), data, &["update", "--recover"])
        .env("HUB_TEST_NO_SYSTEMD", "1")
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .output()
        .unwrap()
}

/// A pid that is not running any more.
fn gone_pid() -> u32 {
    let mut child = common::exe()
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

/// `0.0.1` installed in a plain data folder.
fn installed(data: &DataDir) -> PathBuf {
    let d = data.path();
    put_installed(&d, Some("0.0.1"));
    fs::write(d.join("bin").join("VERSION"), "0.0.1\n").unwrap();
    d
}

fn running_of(pid: u32, started_at: u64) -> String {
    format!(r#"{{"status":"running","pid":{pid},"startedAt":{started_at}}}"#)
}

fn interrupted_result() -> Value {
    json!({
        "status": "failed",
        "step": null,
        "message": "The update was interrupted; went back to 0.0.1.",
        "log": null,
        "kept": "0.0.1",
        "rollbackFailed": false,
    })
}

/// Every file under `bin/`, by name, with its bytes; one deleted while they are read (the moved
/// aside executable, by its cleanup) is left out.
fn bin_files(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = files_under(&d.join("bin"))
        .into_iter()
        .filter_map(|p| {
            let bytes = fs::read(&p).ok()?;
            Some((p, bytes))
        })
        .collect();
    files.sort();
    files
}

/// The `*.old` entries in `bin/`.
fn olds(d: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(d.join("bin"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".old"))
        .collect();
    names.sort();
    names
}

fn exit_ok(out: &Output) {
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

#[test]
fn recover_waits_for_whoever_holds_the_lock() {
    let data = DataDir::new();
    let d = installed(&data);
    let file = d.join("update-result.json");
    let running = running_of(gone_pid(), 1);
    fs::write(&file, &running).unwrap();
    let before = bin_files(&d);
    let lock = hub_client::install_lock::acquire(&d).unwrap();
    let out = recover(&d);
    drop(lock);
    exit_ok(&out);
    assert_eq!(fs::read_to_string(&file).unwrap(), running);
    assert_eq!(bin_files(&d), before);
}

#[test]
fn recover_with_nothing_to_do_writes_nothing() {
    let data = DataDir::new();
    let d = installed(&data);
    let before = bin_files(&d);
    let out = recover(&d);
    exit_ok(&out);
    assert!(!d.join("update-result.json").exists());
    assert_eq!(bin_files(&d), before);
}

#[test]
fn recover_after_an_update_that_died_before_the_swap() {
    for running in [running_of(gone_pid(), 1), {
        // A live process, but not the one that wrote the file (another creation time).
        running_of(std::process::id(), 1)
    }] {
        let data = DataDir::new();
        let d = installed(&data);
        let file = d.join("update-result.json");
        fs::write(&file, &running).unwrap();
        let before = bin_files(&d);
        let out = recover(&d);
        exit_ok(&out);
        assert_eq!(result(&file), interrupted_result(), "{running}");
        assert_eq!(bin_files(&d), before);
    }
}

/// Halfway through a swap, as `install` does it: `VERSION`, the sidecars and the executable
/// renamed to `*.old` in that order, the new executable and its `.test-version` put in, the new
/// `VERSION` not written yet.
fn interrupt_a_swap(d: &Path) {
    let exe = installed_exe(d);
    let old = |p: &Path| PathBuf::from(format!("{}.old", p.display()));
    let version = d.join("bin").join("VERSION");
    fs::rename(&version, old(&version)).unwrap();
    let sidecar = common::sidecar(&exe, "test-version");
    fs::rename(&sidecar, old(&sidecar)).unwrap();
    fs::rename(&exe, old(&exe)).unwrap();
    common::copy_this_build(&exe);
    fs::write(&sidecar, "0.0.2").unwrap();
}

#[test]
fn recover_puts_back_a_swap_that_was_cut_off() {
    let data = DataDir::new();
    let d = installed(&data);
    let before = bin_files(&d);
    interrupt_a_swap(&d);
    let file = d.join("update-result.json");
    fs::write(&file, running_of(gone_pid(), 1)).unwrap();
    let out = recover(&d);
    exit_ok(&out);
    assert_eq!(olds(&d), Vec::<String>::new());
    assert_eq!(
        fs::read_to_string(d.join("bin").join("VERSION"))
            .unwrap()
            .trim(),
        "0.0.1"
    );
    assert_eq!(
        fs::read_to_string(common::sidecar(&installed_exe(&d), "test-version")).unwrap(),
        "0.0.1"
    );
    assert_eq!(result(&file), interrupted_result());
    // Where the running executable could not be deleted it was moved aside; that file is
    // deleted once the process has exited.
    let deadline = Instant::now() + Duration::from_secs(30);
    while bin_files(&d) != before {
        assert!(
            Instant::now() < deadline,
            "bin/ is not the one before: {:?}",
            files_under(&d.join("bin"))
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(olds(&d), Vec::<String>::new());
}

/// A swap cut off before it renamed the executable: only `VERSION` and the sidecar have a `.old`,
/// and the executable in `bin/` (the one running) stays.
#[test]
fn recover_puts_back_a_swap_cut_off_before_the_executable() {
    let data = DataDir::new();
    let d = installed(&data);
    let before = bin_files(&d);
    let exe = installed_exe(&d);
    let old = |p: &Path| PathBuf::from(format!("{}.old", p.display()));
    let version = d.join("bin").join("VERSION");
    fs::rename(&version, old(&version)).unwrap();
    let sidecar = common::sidecar(&exe, "test-version");
    fs::rename(&sidecar, old(&sidecar)).unwrap();
    let file = d.join("update-result.json");
    fs::write(&file, running_of(gone_pid(), 1)).unwrap();
    let out = recover(&d);
    exit_ok(&out);
    assert_eq!(result(&file), interrupted_result());
    assert!(exe.is_file());
    assert_eq!(olds(&d), Vec::<String>::new());
    assert_eq!(bin_files(&d), before);
}

#[test]
fn recover_leaves_a_live_update_alone() {
    let data = DataDir::new();
    let d = installed(&data);
    let file = d.join("update-result.json");
    let me = std::process::id();
    let started_at = hub_platform::native().process_started_at(me).unwrap();
    let running = running_of(me, started_at);
    fs::write(&file, &running).unwrap();
    let out = recover(&d);
    exit_ok(&out);
    assert_eq!(fs::read_to_string(&file).unwrap(), running);
}

/// `0.0.2` installed and running its own `VERSION`, with the old set's `*.old` left over.
fn finished_with_leftovers(d: &Path) {
    let exe = installed_exe(d);
    common::set_test_version(&exe, Some("0.0.2"));
    fs::write(d.join("bin").join("VERSION"), "0.0.2\n").unwrap();
    fs::copy(&exe, format!("{}.old", exe.display())).unwrap();
    fs::write(d.join("bin").join("VERSION.old"), "0.0.1\n").unwrap();
}

#[test]
fn recover_finds_the_swap_finished() {
    let data = DataDir::new();
    let d = installed(&data);
    finished_with_leftovers(&d);
    let file = d.join("update-result.json");
    fs::write(&file, running_of(gone_pid(), 1)).unwrap();
    let out = recover(&d);
    exit_ok(&out);
    assert_eq!(olds(&d), Vec::<String>::new());
    assert_eq!(
        fs::read_to_string(d.join("bin").join("VERSION"))
            .unwrap()
            .trim(),
        "0.0.2"
    );
    assert_eq!(
        result(&file),
        json!({"status":"done","from":null,"to":"0.0.2"})
    );
}

#[test]
fn recover_keeps_a_final_result_and_drops_the_leftovers() {
    let data = DataDir::new();
    let d = installed(&data);
    finished_with_leftovers(&d);
    let file = d.join("update-result.json");
    let done = json!({"status":"done","from":"0.0.1","to":"0.0.2"});
    fs::write(&file, done.to_string()).unwrap();
    let out = recover(&d);
    exit_ok(&out);
    assert_eq!(olds(&d), Vec::<String>::new());
    assert_eq!(result(&file), done);
}
