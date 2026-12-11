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
// Only the tests that run on Linux alone use these two.
#[cfg(unix)]
use common::install_env::run_timed;
#[cfg(unix)]
use std::process::Command;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::install_env::{ARCHIVE, Env, db_backups, real_os};
use common::{VERSION, free_port, sidecar, text};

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

    // The user turns login start and the update check off, picks another port and adds a proxy
    // origin; installing again keeps all four.
    let other = free_port();
    let other_text = other.to_string();
    for args in [
        ["config", "set", "autostart", "off"],
        ["config", "set", "port", &other_text],
        ["config", "set", "update-check", "off"],
        ["config", "add", "proxy-origins", "https://a.example.ts.net"],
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
    assert_eq!(
        e.config()["proxyOrigins"],
        serde_json::json!(["https://a.example.ts.net"])
    );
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
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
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
    assert!(!stderr.contains("Could not go back"), "{stderr}");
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
    common::copy_this_build(&exe);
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
    let out = e.run(
        &e.exe(),
        &["config", "add", "proxy-origins", "https://a.example.ts.net"],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));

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

    // Installing again is a fresh install, with the settings kept; then --purge.
    e.install(&downloaded, &["--port", &port.to_string()]);
    assert_eq!(
        e.config()["proxyOrigins"],
        serde_json::json!(["https://a.example.ts.net"])
    );
    let out = e.run(&e.exe(), &["uninstall", "--purge"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with("Alweice Hub and its data were removed.\n"));
    assert!(e.wait_gone(&e.data()), "the data folder is still there");
    assert!(!e.login_start());
    assert!(!e.on_path());

    // After --purge, an install starts with no proxy origins.
    e.install(&downloaded, &["--port", &port.to_string()]);
    let out = e.run(&e.exe(), &["config", "get", "proxy-origins"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "");
    let out = e.run(&e.exe(), &["uninstall", "--purge"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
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

/// Waits up to 10 s for the lock this process held on `lock_file` to be gone once dropped.
///
/// On Linux the lock (`flock`) belongs to the open file, not to the process, and every child
/// that another test's thread starts while the file is open gets a copy of it until it runs its
/// program (the copy is close-on-exec). Under load that moment can outlast the drop, so the lock
/// is still held when the next command asks for it. `/proc/locks` lists the lock (device and
/// inode of the file) as long as any copy holds it. Elsewhere dropping lets go at once.
fn wait_lock_let_go(lock_file: &Path) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(lock_file).unwrap();
        let (dev, ino) = (meta.dev(), meta.ino());
        // Major and minor as the kernel prints them (glibc's encoding of `dev_t`).
        let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
        let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
        let id = format!("{major:02x}:{minor:02x}:{ino}");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let locks = fs::read_to_string("/proc/locks").unwrap();
            if !locks.lines().any(|l| l.split_whitespace().any(|f| f == id)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = lock_file;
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
    wait_lock_let_go(&data.join("install.lock"));
    // Let go: deleted.
    let out = common::exe()
        .args(["cleanup", "--wait", &pid.to_string()])
        .arg(&bin)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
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
