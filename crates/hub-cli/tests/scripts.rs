//! The real install scripts, run to the end: `cargo xtask render-scripts` fills them with this
//! version and a fake Release server's `http://127.0.0.1:<port>` as `@BASE@`; the server hands
//! out this test build's executable under the release asset's name, with a `SHA256SUMS` for it
//! (and the web app archive). The script downloads, checks and runs `install` as it would from
//! GitHub.
//!
//! PowerShell runs on Windows, POSIX sh on Linux. Every run passes a free port above 7800, a data
//! folder, a fake home and test names; the ones that register login start or change the PATH
//! value are `#[ignore]` and need `HUB_TEST_REAL_OS=1`. On Linux the others run without systemd
//! (`HUB_TEST_NO_SYSTEMD`), so they touch nothing real.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{DataDir, VERSION, exe_at, free_port, text};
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

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

/// One `cargo run -p xtask` at a time.
static RENDER: Mutex<()> = Mutex::new(());

/// Variables cargo sets for the package under test (`CARGO_PKG_NAME`, `CARGO_MANIFEST_DIR`,
/// ...), which must not reach a nested cargo: ring, which xtask uses through hub-client, is
/// fingerprinted with some of them, so cargo would rebuild xtask, and on Windows that fails while
/// `cargo xtask ci` is running the executable. Same list as `is_package_variable` in
/// `xtask/src/ci.rs`, which strips them from the cargo commands xtask runs.
fn is_package_variable(name: &str) -> bool {
    const PREFIXES: &[&str] = &["CARGO_PKG_", "CARGO_MANIFEST_", "CARGO_BIN_"];
    const NAMES: &[&str] = &[
        "CARGO_CRATE_NAME",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_TARGET_TMPDIR",
        "CARGO_RUSTC_CURRENT_DIR",
        "OUT_DIR",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p)) || NAMES.contains(&name)
}

/// `cargo xtask render-scripts --version <VERSION> --base <base> --out <out>`, without the
/// package variables of this test (see `is_package_variable`).
fn render(base: &str, out: &Path) {
    let _one = RENDER.lock().unwrap_or_else(|p| p.into_inner());
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut cmd = Command::new(cargo);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_package_variable) {
            cmd.env_remove(name);
        }
    }
    let status = cmd
        .args([
            "run",
            "--quiet",
            "--package",
            "xtask",
            "--",
            "render-scripts",
        ])
        .args(["--version", VERSION, "--base", base, "--out"])
        .arg(out)
        .current_dir(repo_root())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "render-scripts failed");
}

/// Runs `cmd`; the test fails when it, or something it started, keeps stdout or stderr open
/// longer than 120 s.
fn run_timed(mut cmd: Command) -> Output {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = cmd.spawn().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    rx.recv_timeout(Duration::from_secs(120))
        .expect("the script or something it started kept its output open")
        .unwrap()
}

struct Names {
    run_value: String,
    service: String,
    path_value: String,
}

/// A data folder, a fake home, a temporary folder for the script, test names, a fake Release
/// server serving this build, and the rendered scripts.
struct Setup {
    d: DataDir,
    names: Names,
    server: FakeRelease,
    scripts: PathBuf,
    port: u16,
}

impl Setup {
    fn new() -> Setup {
        let d = DataDir::new();
        let root = d.dir.path().to_path_buf();
        for dir in ["home", "tmp", "scripts"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let server = FakeRelease::start();
        let exe = fs::read(env!("CARGO_BIN_EXE_alweice-hub")).unwrap();
        let tarball = common::web_tarball(VERSION);
        let assets: Vec<(&str, &[u8])> = vec![
            ("alweice-hub-x86_64-pc-windows-msvc.exe", &exe),
            ("alweice-hub-x86_64-unknown-linux-musl", &exe),
            ("alweice-hub-aarch64-unknown-linux-musl", &exe),
            (ARCHIVE, &tarball),
        ];
        for (name, bytes) in &assets {
            server.put(VERSION, name, bytes);
        }
        server.put(
            VERSION,
            "SHA256SUMS",
            common::sha256sums(&assets).as_bytes(),
        );
        let scripts = root.join("scripts");
        render(&server.base(), &scripts);
        let s = suffix();
        Setup {
            names: Names {
                run_value: format!("AlweiceHubTest-{s}"),
                service: format!("alweice-hub-test-{s}"),
                path_value: format!("AlweiceHubTestPath-{s}"),
            },
            server,
            scripts,
            port: free_port(),
            d,
        }
    }

    fn root(&self) -> PathBuf {
        self.d.dir.path().to_path_buf()
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    /// The script's temporary folder (`TEMP`, `TMPDIR`).
    fn tmp(&self) -> PathBuf {
        self.root().join("tmp")
    }

    fn bin(&self) -> PathBuf {
        self.d.path().join("bin")
    }

    fn exe(&self) -> PathBuf {
        common::installed_exe(&self.d.path())
    }

    /// Makes every download of `name` fail its checksum.
    fn break_checksum(&self, name: &str) {
        self.server.put(
            VERSION,
            "SHA256SUMS",
            format!("{}  {name}\n", "0".repeat(64)).as_bytes(),
        );
    }

    /// What the script's process gets on top of the test's environment.
    fn envs(&self, cmd: &mut Command) {
        for name in [
            "HUB_PORT",
            "HUB_WEB_DIR",
            "HUB_TEST_HANG",
            "HUB_TEST_HELPER",
        ] {
            cmd.env_remove(name);
        }
        cmd.env("HUB_DATA_DIR", self.d.path())
            .env("HUB_TEST_HOME", self.home())
            .env("HUB_TEST_RUN_VALUE", &self.names.run_value)
            .env("HUB_TEST_SERVICE_NAME", &self.names.service)
            .env("HUB_TEST_PATH_VALUE", &self.names.path_value)
            .env("HUB_TEST_RELEASE_BASE", self.server.base())
            .env("TEMP", self.tmp())
            .env("TMP", self.tmp())
            .env("TMPDIR", self.tmp());
    }

    /// `<installed exe> <args>` with this setup's names.
    fn installed(&self, args: &[&str]) -> Output {
        let mut cmd = exe_at(&self.exe());
        cmd.args(args);
        self.envs(&mut cmd);
        if !real_os() {
            cmd.env("HUB_TEST_NO_SYSTEMD", "1");
        }
        run_timed(cmd)
    }

    fn status(&self) -> serde_json::Value {
        let out = self.installed(&["status", "--json"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        serde_json::from_str(text(&out.stdout).trim()).unwrap()
    }

    /// After a successful script: installed, on PATH, running this version, temporary folder
    /// gone.
    fn check_installed(&self, out: &Output) {
        self.check_installed_on(out, self.port..=self.port);
    }

    /// `check_installed` for a script that let `install` pick the port: on one in `ports`. The
    /// port it runs on.
    fn check_installed_on(&self, out: &Output, ports: std::ops::RangeInclusive<u16>) -> u16 {
        assert!(
            out.status.success(),
            "stdout: {}\nstderr: {}",
            text(&out.stdout),
            text(&out.stderr)
        );
        let s = self.status();
        let port = s["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap();
        assert!(ports.contains(&port), "{port}");
        let stdout = text(&out.stdout);
        assert!(
            stdout.contains(&format!(
                "Alweice Hub {VERSION} is running at http://127.0.0.1:{port}/."
            )),
            "{stdout}"
        );
        assert!(self.exe().is_file());
        assert_eq!(
            fs::read_to_string(self.bin().join("VERSION"))
                .unwrap()
                .trim(),
            VERSION
        );
        assert_eq!(s["running"], true);
        assert_eq!(s["runningVersion"], VERSION);
        assert!(self.tmp_is_empty(), "the script left its temporary folder");
        port
    }

    /// After a failed script: non-zero, nothing installed, temporary folder gone.
    fn check_failed(&self, out: &Output, message: &str) {
        assert_ne!(out.status.code(), Some(0), "{}", text(&out.stdout));
        let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert!(all.contains(message), "{all}");
        assert!(!self.bin().exists());
        assert!(self.tmp_is_empty(), "the script left its temporary folder");
    }

    fn tmp_is_empty(&self) -> bool {
        fs::read_dir(self.tmp())
            .unwrap()
            .filter_map(Result::ok)
            .all(|e| {
                !e.file_name()
                    .to_string_lossy()
                    .starts_with("alweice-hub-install")
            })
    }
}

/// What a newer install leaves in the data folder: this build in `bin/` as 99.0.0 and a
/// `hub.db`. Every file under `bin/` and `hub.db` with their bytes, to compare after.
fn put_a_newer_install(s: &Setup) -> Vec<(PathBuf, Vec<u8>)> {
    let data = s.d.path();
    common::put_installed(&data, Some("99.0.0"));
    fs::write(s.bin().join("VERSION"), "99.0.0\n").unwrap();
    fs::write(data.join("hub.db"), b"any bytes\x00\x01").unwrap();
    files_and_bytes(s)
}

fn files_and_bytes(s: &Setup) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = common::files_under(&s.bin());
    files.push(s.d.path().join("hub.db"));
    files.sort();
    files
        .into_iter()
        .map(|f| {
            let bytes = fs::read(&f).unwrap();
            (f, bytes)
        })
        .collect()
}

/// After a script that met a newer install: non-zero, the refusal, nothing changed, no
/// `*.old`, no `config.json`, temporary folder gone.
fn check_older_refused(s: &Setup, out: &Output, before: &[(PathBuf, Vec<u8>)]) {
    assert_ne!(out.status.code(), Some(0), "{}", text(&out.stdout));
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    let refusal = format!(
        "Alweice Hub 99.0.0 is installed, which is newer than {VERSION}. To install an older \
         version, run alweice-hub uninstall --purge first."
    );
    assert!(all.contains(&refusal), "{all}");
    assert_eq!(files_and_bytes(s), before);
    assert!(
        common::files_under(&s.bin())
            .iter()
            .all(|f| !f.to_string_lossy().ends_with(".old"))
    );
    assert!(!s.d.path().join("config.json").exists());
    assert!(s.tmp_is_empty(), "the script left its temporary folder");
}

impl Drop for Setup {
    fn drop(&mut self) {
        if self.exe().is_file() {
            let _ = self.installed(&["stop"]);
        }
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
    }
}

#[cfg(windows)]
mod powershell {
    use super::*;

    /// `powershell -Command "& { <settings>; iex (Get-Content <install.ps1> -Raw) }"`, as
    /// `irm ... | iex` runs it.
    fn script(s: &Setup, settings: &str) -> Output {
        run_timed(script_cmd(s, &s.port.to_string(), settings))
    }

    /// The command `script` runs, with `port` in `ALWEICE_HUB_PORT`.
    fn script_cmd(s: &Setup, port: &str, settings: &str) -> Command {
        let ps1 = s.scripts.join("install.ps1");
        let body = format!(
            "& {{ $env:ALWEICE_HUB_PORT='{port}'; {settings} iex (Get-Content -LiteralPath '{}' -Raw) }}",
            ps1.display().to_string().replace('\'', "''")
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &body]);
        s.envs(&mut cmd);
        cmd.env_remove("ALWEICE_HUB_WITH_WEB")
            .env_remove("ALWEICE_HUB_PORT");
        cmd
    }

    #[test]
    #[ignore]
    fn the_script_passes_port_auto_on() {
        if !real_os() {
            return;
        }
        let s = Setup::new();
        let (first, held) = common::free_ports_in_a_row(1);
        drop(held);
        let mut cmd = script_cmd(&s, "auto", "");
        cmd.env("HUB_TEST_AUTO_PORT_FIRST", first.to_string());
        let out = run_timed(cmd);
        s.check_installed_on(&out, first..=first + 99);
    }

    #[test]
    #[ignore]
    fn the_script_installs() {
        if !real_os() {
            return;
        }
        let s = Setup::new();
        let out = script(&s, "");
        s.check_installed(&out);
        assert!(
            text(&out.stdout).contains("Install the web app with: alweice-hub web install"),
            "{}",
            text(&out.stdout)
        );
        let (path, _) = hub_platform::testing::env_value(&s.names.path_value)
            .unwrap()
            .unwrap();
        assert!(path.split(';').any(|e| Path::new(e) == s.bin()), "{path}");
        assert_eq!(
            hub_platform::native()
                .run_value_get(&s.names.run_value)
                .unwrap(),
            Some(format!(
                "\"{}\" serve --data-dir \"{}\"",
                s.exe().display(),
                s.d.path().display()
            ))
        );
    }

    #[test]
    #[ignore]
    fn the_script_installs_the_web_app_too() {
        if !real_os() {
            return;
        }
        let s = Setup::new();
        let out = script(&s, "$env:ALWEICE_HUB_WITH_WEB='1';");
        s.check_installed(&out);
        assert!(
            text(&out.stdout).contains("Set a web sign-in password with: alweice-hub password set")
        );
        let resp = common::http(s.port, "GET", "/", &[], None);
        assert!(resp.body.contains(common::APP_DIV), "{}", resp.body);
    }

    #[test]
    fn a_checksum_mismatch_installs_nothing() {
        let s = Setup::new();
        s.break_checksum("alweice-hub-x86_64-pc-windows-msvc.exe");
        let out = script(&s, "");
        s.check_failed(
            &out,
            "Checksum mismatch: alweice-hub-x86_64-pc-windows-msvc.exe",
        );
    }

    /// `install` fails (here at its first step that reads anything, an invalid config.json):
    /// the script throws, so `powershell -Command` exits non-zero.
    #[test]
    fn a_failed_install_fails_the_script() {
        let s = Setup::new();
        fs::create_dir_all(s.d.path()).unwrap();
        fs::write(s.d.path().join("config.json"), "[]").unwrap();
        let out = script(&s, "");
        s.check_failed(&out, "Install failed at config: config.json is not valid");
        assert!(text(&out.stderr).contains("alweice-hub install failed (code 1)."));
    }

    /// A newer version is installed: `install` refuses before it changes anything.
    #[test]
    fn an_older_script_changes_nothing() {
        let s = Setup::new();
        let before = put_a_newer_install(&s);
        let out = script(&s, "");
        check_older_refused(&s, &out, &before);
    }
}

#[cfg(unix)]
mod sh {
    use super::*;
    use std::os::unix::fs::symlink;

    /// `sh install.sh --port <p> <args>`; `path` replaces PATH when given.
    fn script(s: &Setup, args: &[&str], path: Option<&Path>) -> Output {
        run_timed(script_cmd(s, &s.port.to_string(), args, path))
    }

    /// The command `script` runs, with `port` after `--port`.
    fn script_cmd(s: &Setup, port: &str, args: &[&str], path: Option<&Path>) -> Command {
        let mut cmd = Command::new("sh");
        cmd.arg(s.scripts.join("install.sh"))
            .args(["--port", port])
            .args(args);
        s.envs(&mut cmd);
        if !real_os() {
            cmd.env("HUB_TEST_NO_SYSTEMD", "1");
        }
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        cmd
    }

    #[test]
    fn the_script_passes_port_auto_on() {
        let s = Setup::new();
        let (first, held) = common::free_ports_in_a_row(1);
        drop(held);
        let mut cmd = script_cmd(&s, "auto", &[], None);
        cmd.env("HUB_TEST_AUTO_PORT_FIRST", first.to_string());
        let out = run_timed(cmd);
        s.check_installed_on(&out, first..=first + 99);
    }

    /// A folder with links to the tools the script and `install` use, without curl: a machine
    /// with only wget.
    fn wget_only(s: &Setup) -> PathBuf {
        let dir = s.root().join("wget-only");
        fs::create_dir_all(&dir).unwrap();
        for tool in [
            "sh",
            "dash",
            "mktemp",
            "rm",
            "chmod",
            "uname",
            "id",
            "sha256sum",
            "wget",
            "cat",
        ] {
            let out = Command::new("sh")
                .args(["-c", &format!("command -v {tool}")])
                .output()
                .unwrap();
            let found = text(&out.stdout).trim().to_string();
            if !found.is_empty() {
                symlink(found, dir.join(tool)).unwrap();
            }
        }
        assert!(dir.join("wget").exists(), "wget is not installed");
        dir
    }

    /// A new login shell with only the fake home finds the command.
    fn check_login_shell(s: &Setup) {
        let out = Command::new("env")
            .arg("-i")
            .arg(format!("HOME={}", s.home().display()))
            .args(["bash", "-lc", "command -v alweice-hub"])
            .output()
            .unwrap();
        assert_eq!(text(&out.stdout).trim(), s.exe().display().to_string());
    }

    #[test]
    fn the_script_installs_with_curl() {
        let s = Setup::new();
        let out = script(&s, &[], None);
        s.check_installed(&out);
        check_login_shell(&s);
    }

    #[test]
    fn the_script_installs_with_only_wget() {
        let s = Setup::new();
        let path = wget_only(&s);
        let out = script(&s, &[], Some(&path));
        s.check_installed(&out);
    }

    #[test]
    fn the_script_installs_the_web_app_too() {
        let s = Setup::new();
        let out = script(&s, &["--with-web"], None);
        s.check_installed(&out);
        let resp = common::http(s.port, "GET", "/", &[], None);
        assert!(resp.body.contains(common::APP_DIV), "{}", resp.body);
    }

    #[test]
    fn a_checksum_mismatch_installs_nothing() {
        let s = Setup::new();
        let asset = if cfg!(target_arch = "aarch64") {
            "alweice-hub-aarch64-unknown-linux-musl"
        } else {
            "alweice-hub-x86_64-unknown-linux-musl"
        };
        s.break_checksum(asset);
        let out = script(&s, &[], None);
        s.check_failed(&out, &format!("Checksum mismatch: {asset}"));
    }

    #[test]
    fn a_missing_download_installs_nothing() {
        let s = Setup::new();
        s.server.not_found(VERSION, "SHA256SUMS");
        let out = script(&s, &[], None);
        s.check_failed(&out, "Download failed: SHA256SUMS");
    }

    /// A newer version is installed: `install` refuses before it changes anything.
    #[test]
    fn an_older_script_changes_nothing() {
        let s = Setup::new();
        let before = put_a_newer_install(&s);
        let out = script(&s, &[], None);
        check_older_refused(&s, &out, &before);
    }

    /// With the runner's systemd: login start is the test service, enabled.
    #[test]
    #[ignore]
    fn the_script_registers_the_user_service() {
        if !real_os() {
            return;
        }
        let s = Setup::new();
        let out = script(&s, &[], None);
        s.check_installed(&out);
        let enabled = Command::new("systemctl")
            .args(["--user", "is-enabled", "--quiet"])
            .arg(format!("{}.service", s.names.service))
            .status()
            .unwrap();
        assert!(enabled.success());
        check_login_shell(&s);
    }
}
