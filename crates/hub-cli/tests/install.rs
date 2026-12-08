//! `install`, `uninstall` and `cleanup` as processes, with a fake Release server and test
//! names only: the Run value `AlweiceHubTest-<n>`, the PATH value `AlweiceHubTestPath-<n>`, the
//! service `alweice-hub-test-<n>`, a fake home for the shell start files (`HUB_TEST_HOME`), and
//! a data folder under the system temp folder. Every test removes what it registered, also when
//! it fails.
//!
//! The tests that register login start or change PATH (Windows registry, Linux systemd) are
//! `#[ignore]` and do nothing unless `HUB_TEST_REAL_OS=1`:
//!
//! ```text
//! HUB_TEST_REAL_OS=1 cargo test --workspace --features hub-cli/test-hooks -- --ignored
//! ```

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{DataDir, VERSION, exe_at, free_port, sidecar, text};
use hub_client::testing::fake_release::FakeRelease;

const ARCHIVE: &str = "alweice-web.tar.gz";

fn real_os() -> bool {
    std::env::var("HUB_TEST_REAL_OS").as_deref() == Ok("1")
}

/// Unique per test: tests in one process start within the same clock tick (100 ns on Windows),
/// so a counter tells them apart.
fn suffix() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{nanos}-{n}", std::process::id())
}

/// Runs `cmd` with piped output and fails the test when it has not ended, and closed its
/// stdout and stderr, within 90 s: a background core that kept the caller's pipe would hold it
/// open.
fn run_timed(mut cmd: Command) -> Output {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = cmd.spawn().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    rx.recv_timeout(Duration::from_secs(90))
        .expect("the command or something it started kept its output open")
        .unwrap()
}

/// One install: a data folder, a fake home, test names, a fake Release server, and a cleanup
/// that stops the core and removes login start and the PATH value.
struct Env {
    names: Names,
    tmp: PathBuf,
    server: FakeRelease,
    d: DataDir,
}

#[derive(Clone)]
struct Names {
    run_value: String,
    service: String,
    path_value: String,
}

impl Env {
    fn new() -> Env {
        let s = suffix();
        let d = DataDir::new();
        let tmp = d.dir.path().to_path_buf();
        fs::create_dir_all(tmp.join("home")).unwrap();
        Env {
            names: Names {
                run_value: format!("AlweiceHubTest-{s}"),
                service: format!("alweice-hub-test-{s}"),
                path_value: format!("AlweiceHubTestPath-{s}"),
            },
            tmp,
            server: FakeRelease::start(),
            d,
        }
    }

    fn data(&self) -> PathBuf {
        self.d.path()
    }

    fn home(&self) -> PathBuf {
        self.tmp.join("home")
    }

    fn bin(&self) -> PathBuf {
        self.data().join("bin")
    }

    fn exe(&self) -> PathBuf {
        common::installed_exe(&self.data())
    }

    /// Serves the web app archive of `version`.
    fn publish_web(&self, version: &str) {
        let tarball = common::web_tarball(version);
        self.server.put(version, ARCHIVE, &tarball);
        self.server.put(
            version,
            "SHA256SUMS",
            common::sha256sums(&[(ARCHIVE, &tarball)]).as_bytes(),
        );
    }

    /// A downloaded executable, as the script leaves it in its temporary folder: this build,
    /// with `version` in `.test-version` and, when `fail_serve`, a `.test-fail-serve`.
    fn downloaded(&self, version: &str, fail_serve: bool) -> PathBuf {
        let dir = self.tmp.join(format!("download-{version}-{fail_serve}"));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(format!("alweice-hub-test{}", std::env::consts::EXE_SUFFIX));
        fs::copy(env!("CARGO_BIN_EXE_alweice-hub"), &exe).unwrap();
        if version != VERSION {
            common::set_test_version(&exe, Some(version));
        }
        if fail_serve {
            fs::write(sidecar(&exe, "test-fail-serve"), "").unwrap();
        }
        exe
    }

    /// `<exe> <args>` with this install's folder, home, names and Release server.
    fn cmd(&self, exe: &Path, args: &[&str]) -> Command {
        let mut cmd = exe_at(exe);
        cmd.args(args)
            .env("HUB_DATA_DIR", self.data())
            .env("HUB_TEST_HOME", self.home())
            .env("HUB_TEST_RUN_VALUE", &self.names.run_value)
            .env("HUB_TEST_SERVICE_NAME", &self.names.service)
            .env("HUB_TEST_PATH_VALUE", &self.names.path_value)
            .env("HUB_TEST_RELEASE_BASE", self.server.base());
        cmd
    }

    fn run(&self, exe: &Path, args: &[&str]) -> Output {
        run_timed(self.cmd(exe, args))
    }

    /// `install <args>` run as `exe`, expected to succeed.
    fn install(&self, exe: &Path, args: &[&str]) -> Output {
        let mut all = vec!["install"];
        all.extend_from_slice(args);
        let out = self.run(exe, &all);
        assert!(
            out.status.success(),
            "stdout: {}\nstderr: {}",
            text(&out.stdout),
            text(&out.stderr)
        );
        out
    }

    /// `status --json` from the installed executable.
    fn status(&self) -> serde_json::Value {
        let out = self.run(&self.exe(), &["status", "--json"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        serde_json::from_str(text(&out.stdout).trim()).unwrap()
    }

    fn config(&self) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(self.data().join("config.json")).unwrap()).unwrap()
    }

    fn installed_version(&self) -> String {
        fs::read_to_string(self.bin().join("VERSION"))
            .unwrap()
            .trim()
            .to_string()
    }

    /// The `*.old` entries left in `bin/`.
    fn olds(&self) -> Vec<String> {
        fs::read_dir(self.bin())
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".old"))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether `bin` is on this install's PATH value (Windows) or in the fake home's
    /// `.profile` (Linux).
    fn on_path(&self) -> bool {
        if cfg!(windows) {
            hub_platform::testing::env_value(&self.names.path_value)
                .unwrap()
                .is_some_and(|(v, _)| v.split(';').any(|e| Path::new(e) == self.bin()))
        } else {
            fs::read_to_string(self.home().join(".profile"))
                .unwrap_or_default()
                .contains(&format!("{}/env\"", self.data().display()))
        }
    }

    /// Whether login start is registered (the Run value, or the service enabled).
    fn login_start(&self) -> bool {
        if cfg!(windows) {
            hub_platform::native()
                .run_value_get(&self.names.run_value)
                .unwrap()
                .is_some()
        } else {
            Command::new("systemctl")
                .args(["--user", "is-enabled", "--quiet"])
                .arg(format!("{}.service", self.names.service))
                .status()
                .is_ok_and(|s| s.success())
        }
    }

    /// Waits up to 10 s (Windows' cleanup process) for `path` to be gone.
    fn wait_gone(&self, path: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while path.exists() {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let exe = if self.exe().is_file() {
            self.exe()
        } else {
            PathBuf::from(env!("CARGO_BIN_EXE_alweice-hub"))
        };
        let _ = self.cmd(&exe, &["stop"]).output();
        let p = hub_platform::native();
        if cfg!(windows) {
            let _ = p.run_value_remove(&self.names.run_value);
            let _ = hub_platform::testing::remove_startup_approved(&self.names.run_value);
            let _ = hub_platform::testing::remove_env_value(&self.names.path_value);
        } else {
            let unit = format!("{}.service", self.names.service);
            for args in [["stop", unit.as_str()], ["disable", unit.as_str()]] {
                let _ = Command::new("systemctl").arg("--user").args(args).output();
            }
            let _ = hub_platform::testing::remove_user_unit(&self.names.service);
        }
        // DataDir's own drop stops anything left with the plain executable.
    }
}

fn http_root(port: u16) -> common::Resp {
    common::http(port, "GET", "/", &[], None)
}

/// A fresh install, the same again, and again after the user changed the settings.
#[test]
#[ignore]
fn install_rerun_and_user_settings() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    let downloaded = e.downloaded(VERSION, false);
    let started = Instant::now();
    let out = e.install(&downloaded, &["--port", &port.to_string()]);
    assert!(started.elapsed() < Duration::from_secs(60));
    let stdout = text(&out.stdout);
    let url = format!("http://127.0.0.1:{port}/");
    assert!(
        stdout.starts_with(&format!("Alweice Hub {VERSION} is running at {url}.\n")),
        "{stdout}"
    );
    assert!(stdout.contains("Install the web app with: alweice-hub web install\n"));
    assert!(stdout.contains("Open a new terminal to use the alweice-hub command.\n"));
    assert!(e.exe().is_file());
    assert_eq!(e.installed_version(), VERSION);
    assert_eq!(e.config()["autostart"], true);
    assert_eq!(e.config()["port"], port);
    assert!(e.on_path());
    assert!(e.login_start());
    let s = e.status();
    assert_eq!(s["running"], true);
    assert_eq!(s["runningVersion"], VERSION);
    assert_eq!(s["port"], port);
    let pid = s["pid"].clone();
    assert_eq!(http_root(port).status, 404);
    assert!(e.olds().is_empty());

    // Again: nothing downloaded, the same core, nothing added.
    let out = e.install(&downloaded, &["--port", &port.to_string()]);
    let stdout = text(&out.stdout);
    assert!(!stdout.contains("Open a new terminal"), "{stdout}");
    assert!(e.server.requests().is_empty());
    assert_eq!(e.status()["pid"], pid);
    assert!(e.login_start());
    if cfg!(windows) {
        let (value, _) = hub_platform::testing::env_value(&e.names.path_value)
            .unwrap()
            .unwrap();
        assert_eq!(value.matches(&*e.bin().display().to_string()).count(), 1);
    }

    // The user turns login start and the update check off and picks another port; installing
    // again keeps all three.
    let other = free_port();
    for args in [
        ["config", "set", "autostart", "off"],
        ["config", "set", "port", &other.to_string()],
        ["config", "set", "update-check", "off"],
    ] {
        let out = e.run(&e.exe(), &args);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }
    assert!(!e.login_start());
    let out = e.install(&downloaded, &["--port", &port.to_string()]);
    assert!(
        text(&out.stdout).contains(&format!(
            "Port is already set to {other}; change it with alweice-hub config set port {port}.\n"
        )),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(e.config()["autostart"], false);
    assert_eq!(e.config()["port"], other);
    assert_eq!(e.config()["updateCheck"], false);
    assert!(!e.login_start());
    assert_eq!(e.status()["running"], true);
}

/// 0.0.1 with the web app, then 0.0.2 over it while the core runs: both change.
#[test]
#[ignore]
fn a_newer_version_replaces_the_running_one() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.publish_web("0.0.1");
    e.publish_web("0.0.2");
    let out = e.install(
        &e.downloaded("0.0.1", false),
        &["--port", &port.to_string(), "--with-web"],
    );
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains(&format!("Web app: http://127.0.0.1:{port}/\n")),
        "{stdout}"
    );
    assert!(stdout.contains("Set a web sign-in password with: alweice-hub password set\n"));
    assert!(http_root(port).body.contains(common::APP_DIV));
    assert_eq!(e.status()["runningVersion"], "0.0.1");

    e.install(&e.downloaded("0.0.2", false), &[]);
    let s = e.status();
    assert_eq!(s["runningVersion"], "0.0.2");
    assert_eq!(s["version"], "0.0.2");
    assert_eq!(e.installed_version(), "0.0.2");
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert_eq!(
        fs::read_to_string(e.bin().join("alweice-web").join("version.txt"))
            .unwrap()
            .trim(),
        "0.0.2"
    );
    assert!(http_root(port).body.contains(common::APP_DIV));
}

/// The new version's core does not start: the old one is back, running.
#[test]
#[ignore]
fn a_new_version_that_does_not_start_is_rolled_back() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.install(
        &e.downloaded("0.0.1", false),
        &["--port", &port.to_string()],
    );
    let out = e.run(&e.downloaded("0.0.2", true), &["install"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.starts_with("Install failed at start: Alweice Hub did not start. Kept 0.0.1. Log: "),
        "{stderr}"
    );
    assert_eq!(e.installed_version(), "0.0.1");
    assert!(!sidecar(&e.exe(), "test-fail-serve").exists());
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    let s = e.status();
    assert_eq!(s["runningVersion"], "0.0.1");
    assert!(e.login_start());
}

/// A swap an earlier run left half done is put back before installing.
#[test]
#[ignore]
fn an_unfinished_swap_is_put_back_first() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    let first = e.downloaded("0.0.1", false);
    e.install(&first, &["--port", &port.to_string()]);
    let out = e.run(&e.exe(), &["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    // As if the run that installed 0.0.2 died after copying the executable: the old set is
    // *.old, the new executable (which would not even start) is in place, VERSION still says
    // 0.0.1.
    let exe = e.exe();
    let old = |p: &Path| PathBuf::from(format!("{}.old", p.display()));
    fs::rename(&exe, old(&exe)).unwrap();
    let version_file = sidecar(&exe, "test-version");
    fs::rename(&version_file, old(&version_file)).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_alweice-hub"), &exe).unwrap();
    fs::write(&version_file, "0.0.2").unwrap();
    fs::write(sidecar(&exe, "test-fail-serve"), "").unwrap();

    e.install(&first, &[]);
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert!(!sidecar(&exe, "test-fail-serve").exists());
    assert_eq!(fs::read_to_string(&version_file).unwrap(), "0.0.1");
    assert_eq!(e.installed_version(), "0.0.1");
    assert_eq!(e.status()["runningVersion"], "0.0.1");
}

/// A fresh install on a port in use: the message, and nothing left behind.
#[test]
#[ignore]
fn a_fresh_install_on_a_used_port_leaves_nothing() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let out = e.run(
        &e.downloaded(VERSION, false),
        &["install", "--port", &port.to_string()],
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "Install failed at start: Port {port} is in use. Run the install command again with \
             --port <port> (Windows: set $env:ALWEICE_HUB_PORT first). Log: {}",
            e.data().join("logs").join("core.log").display()
        )
    );
    assert!(!e.bin().exists());
    assert!(!e.on_path());
    assert!(!e.login_start());
    assert!(!e.data().join("env").exists());
    // The settings and the folder stay.
    assert_eq!(e.config()["port"], port);
}

/// `uninstall` keeps the data; `uninstall --purge` removes the folder.
#[test]
#[ignore]
fn uninstall_and_purge() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    let downloaded = e.downloaded(VERSION, false);
    e.install(&downloaded, &["--port", &port.to_string()]);
    let pid = e.status()["pid"].as_u64().unwrap() as u32;

    let out = e.run(&e.exe(), &["uninstall"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.starts_with(&format!(
            "Alweice Hub was removed. Your data is still in {}; delete that folder, or run the \
             install command again to use it.\n",
            e.data().display()
        )),
        "{stdout}"
    );
    assert_eq!(
        stdout.contains("Linger was left as it is. To turn it off: loginctl disable-linger "),
        cfg!(unix)
    );
    assert!(!hub_platform::native().is_alive(pid));
    assert!(!e.login_start());
    assert!(!e.on_path());
    assert!(e.wait_gone(&e.bin()), "bin/ is still there");
    for kept in ["hub.db", "config.json", "logs"] {
        assert!(e.data().join(kept).exists(), "{kept}");
    }

    // Installing again is a fresh install; then --purge.
    e.install(&downloaded, &["--port", &port.to_string()]);
    let out = e.run(&e.exe(), &["uninstall", "--purge"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with("Alweice Hub and its data were removed.\n"));
    assert!(e.wait_gone(&e.data()), "the data folder is still there");
    assert!(!e.login_start());
    assert!(!e.on_path());
}

/// A core that answers nothing and whose start time does not match cannot be stopped:
/// `uninstall` removes nothing.
#[test]
#[ignore]
fn uninstall_removes_nothing_when_the_core_does_not_stop() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.install(
        &e.downloaded(VERSION, false),
        &["--port", &port.to_string()],
    );
    let out = e.run(&e.exe(), &["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let mut serve = e.cmd(&e.exe(), &["serve", "--data-dir"]);
    serve.arg(e.data()).env("HUB_TEST_HANG", "1");
    let core = common::Core::start(serve);
    let json = e.data().join("core.json");
    let mut recorded: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&json).unwrap()).unwrap();
    recorded["startedAt"] = serde_json::json!(1000);
    fs::write(&json, recorded.to_string()).unwrap();

    let out = e.run(&e.exe(), &["uninstall"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "Uninstall stopped: Alweice Hub is still running (pid {}). Nothing was removed. Log: {}",
            core.pid(),
            e.data().join("logs").join("core.log").display()
        )
    );
    assert!(e.exe().is_file());
    assert!(e.on_path());
    assert!(e.login_start());
    drop(core);
    let _ = fs::remove_file(&json);
}

/// Another install or uninstall holds the lock: refused, nothing changed.
#[test]
fn only_one_install_or_uninstall_at_a_time() {
    let e = Env::new();
    let _held = hub_client::install_lock::acquire(&e.data()).unwrap();
    let downloaded = e.downloaded(VERSION, false);
    for (exe, args) in [
        (&downloaded, vec!["install", "--port", "1"]),
        (&downloaded, vec!["uninstall"]),
    ] {
        let out = e.run(exe, &args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            text(&out.stderr).trim(),
            "Another install or uninstall is running. Try again when it finishes.",
            "{args:?}"
        );
    }
    assert!(!e.bin().exists());
    assert!(!e.data().join("config.json").exists());
}

/// `install` is not in the help; `uninstall` is.
#[test]
fn install_and_cleanup_are_hidden() {
    let out = common::exe().arg("--help").output().unwrap();
    let help = text(&out.stdout);
    assert!(help.contains("uninstall"), "{help}");
    assert!(!help.contains("  install"), "{help}");
    assert!(!help.contains("cleanup"), "{help}");
}

/// `cleanup --wait` deletes the folder once the process it waits for has exited.
#[test]
fn cleanup_waits_for_the_process_then_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gone");
    fs::create_dir_all(target.join("sub")).unwrap();
    fs::write(target.join("sub").join("f"), "x").unwrap();
    // This test process is alive: cleanup waits for it, so start one that ends soon.
    let mut sleeper = common::exe()
        .args(["serve", "--port", "0", "--data-dir"])
        .arg(dir.path().join("data"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut cleanup = common::exe()
        .args(["cleanup", "--wait", &sleeper.id().to_string()])
        .arg(&target)
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(target.exists(), "deleted before the process ended");
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
    assert!(cleanup.wait().unwrap().success());
    assert!(!target.exists());
}

/// Linux without systemd (WSL1, containers): installed and running, never starting by itself.
/// Nothing real is touched: no systemd, a fake home.
#[cfg(unix)]
#[test]
fn without_systemd_it_installs_and_says_it_will_not_start_by_itself() {
    let e = Env::new();
    let port = free_port();
    let downloaded = e.downloaded(VERSION, false);
    let mut cmd = e.cmd(&downloaded, &["install", "--port", &port.to_string()]);
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = run_timed(cmd);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("This machine will not start Alweice Hub automatically.\n"),
        "{stdout}"
    );
    assert!(e.on_path());
    let mut cmd = e.cmd(&e.exe(), &["status", "--json"]);
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let s: serde_json::Value = serde_json::from_str(text(&run_timed(cmd).stdout).trim()).unwrap();
    assert_eq!(s["running"], true);
    assert_eq!(s["runningVersion"], VERSION);

    // A login shell of the fake home finds it.
    let out = Command::new("env")
        .arg("-i")
        .arg(format!("HOME={}", e.home().display()))
        .args(["sh", "-lc", "command -v alweice-hub"])
        .output()
        .unwrap();
    assert_eq!(text(&out.stdout).trim(), e.exe().display().to_string());

    let mut cmd = e.cmd(&e.exe(), &["uninstall"]);
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = run_timed(cmd);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(!e.bin().exists());
    assert!(!e.on_path());
}

/// `cleanup` leaves the folder alone while an install holds its lock.
#[test]
fn cleanup_does_not_delete_under_a_running_install() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let bin = data.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("new"), "x").unwrap();
    let held = hub_client::install_lock::acquire(&data).unwrap();
    let mut gone = common::exe()
        .arg("--version")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    let out = common::exe()
        .args(["cleanup", "--wait", &pid.to_string()])
        .arg(&bin)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(bin.join("new").exists());
    drop(held);
    // Let go: deleted.
    let out = common::exe()
        .args(["cleanup", "--wait", &pid.to_string()])
        .arg(&bin)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!bin.exists());
    assert!(data.join("install.lock").exists());
}

/// Nothing installed, no data folder: `uninstall` says so and does not make the folder.
#[test]
#[ignore]
fn uninstall_without_a_data_folder_makes_none() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    assert!(!e.data().exists());
    let out = e.run(Path::new(env!("CARGO_BIN_EXE_alweice-hub")), &["uninstall"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "Alweice Hub is not installed: {} does not exist.\n",
            e.data().display()
        )
    );
    assert!(!e.data().exists());
}

/// A swap that stopped before renaming the executable put nothing new in: only what was
/// renamed comes back, and the web app (never renamed) is kept.
#[test]
#[ignore]
fn a_swap_stopped_before_the_executable_keeps_the_web_app() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.publish_web("0.0.1");
    let first = e.downloaded("0.0.1", false);
    e.install(&first, &["--port", &port.to_string(), "--with-web"]);
    let out = e.run(&e.exe(), &["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    // Only VERSION was renamed when the run died.
    let version = e.bin().join("VERSION");
    fs::rename(&version, e.bin().join("VERSION.old")).unwrap();

    e.install(&first, &[]);
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert_eq!(e.installed_version(), "0.0.1");
    assert!(e.bin().join("alweice-web").join("index.html").is_file());
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    // Nothing was downloaded again.
    assert_eq!(
        e.server
            .requests()
            .iter()
            .filter(|r| r.ends_with(ARCHIVE))
            .count(),
        1
    );
}

/// A rollback that could not rename the web app back left only `alweice-web.old`: the next
/// install renames it back instead of deleting the only copy.
#[test]
#[ignore]
fn a_lone_old_web_app_is_put_back() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.publish_web(VERSION);
    let downloaded = e.downloaded(VERSION, false);
    e.install(&downloaded, &["--port", &port.to_string(), "--with-web"]);
    let out = e.run(&e.exe(), &["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let web = e.bin().join("alweice-web");
    fs::rename(&web, e.bin().join("alweice-web.old")).unwrap();

    e.install(&downloaded, &[]);
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert!(web.join("index.html").is_file());
}

/// Linux: a PATH step that fails halfway (`.bashrc` cannot be written) leaves no PATH line and
/// no `env` behind. No systemd, a fake home: nothing real is touched.
#[cfg(unix)]
#[test]
fn a_path_step_that_fails_halfway_leaves_no_line() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::new();
    let bashrc = e.home().join(".bashrc");
    fs::write(&bashrc, "# mine\n").unwrap();
    fs::set_permissions(&bashrc, fs::Permissions::from_mode(0o444)).unwrap();
    let downloaded = e.downloaded(VERSION, false);
    let mut cmd = e.cmd(
        &downloaded,
        &["install", "--port", &free_port().to_string()],
    );
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = run_timed(cmd);
    fs::set_permissions(&bashrc, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).starts_with("Install failed at path: "),
        "{}",
        text(&out.stderr)
    );
    assert!(!e.on_path());
    assert!(
        !fs::read_to_string(e.home().join(".profile"))
            .unwrap_or_default()
            .contains("added by Alweice Hub")
    );
    assert!(!e.data().join("env").exists());
    assert!(!e.bin().exists());
}
