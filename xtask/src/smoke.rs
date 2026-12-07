//! `installer-smoke`: installs, updates and uninstalls the real Windows installer, checking the
//! login item, the user's PATH, `desktop.json` and the running app after each step. It changes
//! the machine it runs on, so it only runs on CI or with `--allow-install` on a test machine.
// Only the Windows runner calls the checks below; their tests run everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

pub const REFUSAL: &str = "installer-smoke installs software; it only runs on CI (or with --allow-install on a test machine).";

pub const SERVICE: &str = "alweice-hub-test-ci";
pub const PORT: u16 = 7811;

/// `true` only when GitHub Actions says so, or the caller asked for it.
pub fn may_install(github_actions: Option<&str>, allow_install: bool) -> bool {
    allow_install || github_actions == Some("true")
}

/// What `post-install` writes to the desktop login item for `install_dir`.
pub fn expected_run_value(install_dir: &str, port: u16) -> String {
    format!(r#""{install_dir}\Alweice Hub.exe" "--background" "--port" "{port}""#)
}

fn same_entry(a: &str, b: &str) -> bool {
    let normal = |s: &str| s.trim_end_matches(['\\', '/']).to_lowercase();
    normal(a) == normal(b)
}

/// How many entries of a PATH value name `dir`.
pub fn path_count(raw: &str, dir: &str) -> usize {
    raw.split(';').filter(|e| same_entry(e, dir)).count()
}

/// The user's PATH (value and type) is the same before and after; both missing counts as the same.
pub fn path_unchanged(before: &Option<(String, String)>, after: &Option<(String, String)>) -> bool {
    before == after
}

/// Arguments for the installer. NSIS reads `/D=` only as the last argument and without quotes,
/// even when the path has spaces, so the caller passes these verbatim.
pub fn setup_args(passive: bool, port: u16, install_dir: &str) -> Vec<String> {
    let mut args: Vec<String> = if passive {
        vec!["/P".into(), "/UPDATE".into()]
    } else {
        vec!["/S".into()]
    };
    args.push(format!("/PORT={port}"));
    args.push(format!("/D={install_dir}"));
    args
}

/// The lines `text` gained after its first `before` bytes.
pub fn new_lines(text: &str, before: usize) -> &str {
    text.get(before..).unwrap_or("")
}

pub fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

#[derive(Debug, Default)]
struct Options {
    setup: Option<std::path::PathBuf>,
    fail_after_stop_setup: Option<std::path::PathBuf>,
    allow_install: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--allow-install" => o.allow_install = true,
            flag @ ("--setup" | "--fail-after-stop-setup") => {
                i += 1;
                let v = args.get(i).ok_or_else(|| format!("{flag} needs a value"))?;
                let path = std::path::PathBuf::from(v);
                if flag == "--setup" {
                    o.setup = Some(path);
                } else {
                    o.fail_after_stop_setup = Some(path);
                }
            }
            other => return Err(format!("Unexpected argument {other}")),
        }
        i += 1;
    }
    Ok(o)
}

pub fn run(args: &[String]) -> bool {
    let o = match parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprint!("{}", crate::USAGE);
            return false;
        }
    };
    let github = std::env::var("GITHUB_ACTIONS").ok();
    if !may_install(github.as_deref(), o.allow_install) {
        eprintln!("{REFUSAL}");
        return false;
    }
    let (Some(setup), Some(fail_setup)) = (o.setup, o.fail_after_stop_setup) else {
        eprintln!("installer-smoke needs --setup and --fail-after-stop-setup");
        return false;
    };
    #[cfg(windows)]
    {
        windows_smoke::run(&setup, &fail_setup)
    }
    #[cfg(not(windows))]
    {
        let _ = (setup, fail_setup);
        eprintln!("installer-smoke runs on Windows only");
        false
    }
}

#[cfg(windows)]
mod windows_smoke {
    use std::net::TcpListener;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{dist, repo_root, versions};

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Alweice Hub";
    const SETUP_LIMIT: Duration = Duration::from_secs(300);
    const START_LIMIT: Duration = Duration::from_secs(30);

    fn desktop_name() -> String {
        format!("{SERVICE}-desktop")
    }

    fn run_value(name: &str) -> Option<String> {
        windows_registry::CURRENT_USER
            .open(RUN_KEY)
            .and_then(|k| k.get_string(name))
            .ok()
    }

    /// The user's PATH as stored (not expanded) and its type.
    fn user_path() -> Option<(String, String)> {
        let key = windows_registry::CURRENT_USER.open("Environment").ok()?;
        let ty = key.get_type("Path").ok()?;
        let value = key.get_string("Path").ok()?;
        Some((value, format!("{ty:?}")))
    }

    fn uninstall_version() -> Option<String> {
        windows_registry::CURRENT_USER
            .open(UNINSTALL_KEY)
            .and_then(|k| k.get_string("DisplayVersion"))
            .ok()
    }

    fn uninstall_key_exists() -> bool {
        windows_registry::CURRENT_USER.open(UNINSTALL_KEY).is_ok()
    }

    /// Every file under `dir` with its content; `None` when `dir` does not exist.
    fn snapshot(dir: &Path) -> Option<Vec<(PathBuf, Vec<u8>)>> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push((p.clone(), std::fs::read(&p).unwrap_or_default()));
                }
            }
        }
        if !dir.exists() {
            return None;
        }
        let mut out = Vec::new();
        walk(dir, &mut out);
        out.sort();
        Some(out)
    }

    struct Smoke {
        setup: PathBuf,
        fail_setup: PathBuf,
        tmp: PathBuf,
        data: PathBuf,
        dir: PathBuf,
        version: String,
        target: PathBuf,
        /// Every app pid seen, for the clean-up.
        pids: Vec<u32>,
    }

    impl Smoke {
        fn dir_str(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }

        fn cli(&self) -> PathBuf {
            self.dir.join("bin").join("alweice-hub.exe")
        }

        fn app(&self) -> PathBuf {
            self.dir.join("Alweice Hub.exe")
        }

        fn env(&self, cmd: &mut Command) {
            cmd.env("HUB_DATA_DIR", &self.data)
                .env("HUB_SERVICE_NAME", SERVICE)
                .env("HUB_UPDATE_CHECK", "off");
        }

        fn log_text(&self) -> String {
            std::fs::read_to_string(self.data.join("logs").join("hub.log")).unwrap_or_default()
        }

        fn desktop_json(&self) -> Option<serde_json::Value> {
            let bytes = std::fs::read(self.data.join("desktop.json")).ok()?;
            serde_json::from_slice(&bytes).ok()
        }

        fn desktop_pid(&self) -> Option<u32> {
            self.desktop_json()?["pid"].as_u64().map(|p| p as u32)
        }

        fn window_open(&self) -> Option<bool> {
            self.desktop_json()?["windowOpen"].as_bool()
        }

        /// Prints the step, what was expected and found, the log's tail and desktop.json.
        fn check(&self, step: &str, ok: bool, expected: &str, actual: &str) -> Result<(), String> {
            if ok {
                return Ok(());
            }
            eprintln!("FAILED {step}");
            eprintln!("  expected: {expected}");
            eprintln!("  actual:   {actual}");
            eprintln!("--- hub.log (last 50 lines) ---");
            eprintln!("{}", last_lines(&self.log_text(), 50));
            eprintln!("--- desktop.json ---");
            eprintln!(
                "{}",
                std::fs::read_to_string(self.data.join("desktop.json"))
                    .unwrap_or_else(|e| format!("({e})"))
            );
            Err(format!("{step}: expected {expected}, got {actual}"))
        }

        /// Runs a Setup (or `uninstall.exe`) and waits for that process only, at most 5 minutes.
        fn run_installer(
            &self,
            exe: &Path,
            raw_args: &[String],
            path_prefix: Option<&Path>,
        ) -> Result<i32, String> {
            let mut cmd = Command::new(exe);
            self.env(&mut cmd);
            for a in raw_args {
                cmd.raw_arg(a);
            }
            if let Some(prefix) = path_prefix {
                let mut path = prefix.as_os_str().to_owned();
                path.push(";");
                path.push(std::env::var_os("PATH").unwrap_or_default());
                cmd.env("PATH", path);
            }
            println!("running {} {}", exe.display(), raw_args.join(" "));
            let mut child = cmd
                .stdin(Stdio::null())
                .spawn()
                .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
            let began = Instant::now();
            loop {
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    let code = status.code().unwrap_or(-1);
                    println!("  exit code {code} after {:?}", began.elapsed());
                    return Ok(code);
                }
                if began.elapsed() > SETUP_LIMIT {
                    let _ = child.kill();
                    return Err(format!("{} did not finish within 5 minutes", exe.display()));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }

        fn setup(&self, setup: &Path, passive: bool, port: u16) -> Result<i32, String> {
            self.run_installer(setup, &setup_args(passive, port, &self.dir_str()), None)
        }

        /// The desktop install's own command, with the test environment.
        fn hub(&self, args: &[&str]) -> std::process::Output {
            let mut cmd = Command::new(self.cli());
            self.env(&mut cmd);
            cmd.args(args)
                .stdin(Stdio::null())
                .output()
                .unwrap_or_else(|e| panic!("cannot run {}: {e}", self.cli().display()))
        }

        /// `(desktop.running, state)` from `status --json --port <port>`.
        fn status(&self, port: u16) -> (bool, String) {
            let out = self.hub(&["status", "--json", "--port", &port.to_string()]);
            let v: serde_json::Value =
                serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
            (
                v["desktop"]["running"].as_bool().unwrap_or(false),
                v["state"].as_str().unwrap_or("").to_string(),
            )
        }

        /// Waits up to 30 s for the app to run with its core answering on `port`.
        fn wait_running(&mut self, port: u16) -> bool {
            let began = Instant::now();
            loop {
                if self.status(port) == (true, "running".to_string()) {
                    if let Some(pid) = self.desktop_pid() {
                        self.pids.push(pid);
                    }
                    return true;
                }
                if began.elapsed() > START_LIMIT {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }

        fn expect_running(&mut self, step: &str, port: u16) -> Result<(), String> {
            let ok = self.wait_running(port);
            let actual = format!("{:?}", self.status(port));
            self.check(step, ok, "running within 30 s", &actual)
        }

        fn hub_ok(&self, step: &str, args: &[&str]) -> Result<(), String> {
            let out = self.hub(args);
            let actual = format!(
                "exit {:?}, stdout {:?}, stderr {:?}",
                out.status.code(),
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            self.check(
                step,
                out.status.success(),
                &format!("{args:?} succeeds"),
                &actual,
            )
        }

        fn nothing_installed(&self, step: &str) -> Result<(), String> {
            self.check(
                step,
                !self.dir.exists(),
                "no install folder",
                &format!("{} exists", self.dir.display()),
            )?;
            let desktop = run_value(&desktop_name());
            self.check(
                step,
                desktop.is_none(),
                "no desktop login item",
                &format!("{desktop:?}"),
            )?;
            self.check(
                step,
                !uninstall_key_exists(),
                "no uninstall key",
                "the uninstall key exists",
            )
        }

        fn path_once(&self, step: &str) -> Result<(), String> {
            let bin = self.dir.join("bin").to_string_lossy().into_owned();
            let path = user_path();
            let count = path.as_ref().map_or(0, |(v, _)| path_count(v, &bin));
            self.check(
                step,
                count == 1,
                &format!("{bin} exactly once in the user's PATH"),
                &format!("{count} times in {path:?}"),
            )
        }

        fn scenarios(&mut self) -> Result<(), String> {
            let version = self.version.clone();
            let setup = self.setup.clone();
            let fail_setup = self.fail_setup.clone();
            let desktop = desktop_name();
            let want_entry = |s: &Smoke, port: u16| expected_run_value(&s.dir_str(), port);

            // 1. A path with % is refused before anything is written.
            let good_dir = self.dir.clone();
            self.dir = self.tmp.join("100%done");
            let code = self.setup(&setup, false, PORT)?;
            self.check(
                "1 percent path",
                code != 0,
                "a non-zero exit code",
                &code.to_string(),
            )?;
            self.nothing_installed("1 percent path")?;
            self.dir = good_dir;
            println!("ok 1 percent path");

            // 2. The npm version on PATH is refused and nothing changes.
            let npm_bin = self.tmp.join("npm-bin");
            std::fs::create_dir_all(&npm_bin).map_err(|e| e.to_string())?;
            std::fs::write(npm_bin.join("alweice-hub.cmd"), "@echo off\r\n")
                .map_err(|e| e.to_string())?;
            let path_before = user_path();
            let data_before = snapshot(&self.data);
            let args = setup_args(false, PORT, &self.dir_str());
            let code = self.run_installer(&setup, &args, Some(&npm_bin))?;
            self.check(
                "2 npm on PATH",
                code != 0,
                "a non-zero exit code",
                &code.to_string(),
            )?;
            self.nothing_installed("2 npm on PATH")?;
            let path_after = user_path();
            self.check(
                "2 npm on PATH",
                path_unchanged(&path_before, &path_after),
                &format!("PATH unchanged: {path_before:?}"),
                &format!("{path_after:?}"),
            )?;
            self.check(
                "2 npm on PATH",
                snapshot(&self.data) == data_before,
                "the data folder unchanged",
                "it changed",
            )?;
            println!("ok 2 npm on PATH");

            // 3. Fresh silent install.
            set_run_value(SERVICE, "dummy")?;
            std::fs::create_dir_all(&self.data).map_err(|e| e.to_string())?;
            std::fs::write(self.data.join("marker.txt"), "keep").map_err(|e| e.to_string())?;
            std::fs::write(
                self.data.join("desktop.json"),
                r#"{"app":"C:\\nowhere\\Alweice Hub.exe","pid":null,"startedAt":null,"port":null,"windowOpen":true}"#,
            )
            .map_err(|e| e.to_string())?;
            let code = self.setup(&setup, false, PORT)?;
            self.check(
                "3 fresh install",
                code == 0,
                "exit code 0",
                &code.to_string(),
            )?;
            self.expect_running("3 fresh install", PORT)?;
            let open = self.window_open();
            self.check(
                "3 fresh install",
                open == Some(false),
                "windowOpen false",
                &format!("{open:?}"),
            )?;
            let entry = run_value(&desktop);
            let want = want_entry(self, PORT);
            self.check(
                "3 fresh install",
                entry.as_deref() == Some(want.as_str()) && self.app().is_file(),
                &want,
                &format!("{entry:?}"),
            )?;
            self.path_once("3 fresh install")?;
            let lnk = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(r"Microsoft\Windows\Start Menu\Programs\Alweice Hub.lnk");
            self.check(
                "3 fresh install",
                lnk.is_file(),
                &format!("{} exists", lnk.display()),
                "missing",
            )?;
            let shown = uninstall_version();
            self.check(
                "3 fresh install",
                shown.as_deref() == Some(version.as_str()),
                &version,
                &format!("{shown:?}"),
            )?;
            println!("ok 3 fresh install");

            // 4. Update while running in the background.
            let pid_before = self.desktop_pid();
            let entry_before = run_value(&desktop);
            let log_before = self.log_text().len();
            let code = self.setup(&setup, false, PORT)?;
            self.check(
                "4 update in background",
                code == 0,
                "exit code 0",
                &code.to_string(),
            )?;
            self.expect_running("4 update in background", PORT)?;
            let pid_after = self.desktop_pid();
            self.check(
                "4 update in background",
                pid_after != pid_before,
                &format!("a pid other than {pid_before:?}"),
                &format!("{pid_after:?}"),
            )?;
            let open = self.window_open();
            self.check(
                "4 update in background",
                open == Some(false),
                "windowOpen false",
                &format!("{open:?}"),
            )?;
            let entry_after = run_value(&desktop);
            self.check(
                "4 update in background",
                entry_after == entry_before,
                &format!("{entry_before:?}"),
                &format!("{entry_after:?}"),
            )?;
            self.path_once("4 update in background")?;
            self.check(
                "4 update in background",
                self.data.join("marker.txt").is_file(),
                "marker.txt kept",
                "missing",
            )?;
            let log = self.log_text();
            let added = new_lines(&log, log_before);
            self.check(
                "4 update in background",
                added.contains("installer: stop")
                    && added.contains("installer: post-install")
                    && !added.contains("installer: uninstall"),
                "installer: stop and post-install, no uninstall",
                added,
            )?;
            println!("ok 4 update in background");

            // 5. Update while the window is open.
            self.hub_ok("5 update with window", &["stop"])?;
            let mut app = Command::new(self.app());
            self.env(&mut app);
            let child = app
                .args(["--port", &PORT.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("cannot start the app: {e}"))?;
            self.pids.push(child.id());
            let began = Instant::now();
            while !(self.window_open() == Some(true)
                && self.status(PORT) == (true, "running".to_string()))
            {
                if began.elapsed() > START_LIMIT {
                    return self.check(
                        "5 update with window",
                        false,
                        "window open and running",
                        "not",
                    );
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            let pid_before = self.desktop_pid();
            let code = self.setup(&setup, false, PORT)?;
            self.check(
                "5 update with window",
                code == 0,
                "exit code 0",
                &code.to_string(),
            )?;
            self.expect_running("5 update with window", PORT)?;
            let pid_after = self.desktop_pid();
            self.check(
                "5 update with window",
                pid_after != pid_before,
                "another pid",
                &format!("{pid_after:?}"),
            )?;
            let open = self.window_open();
            self.check(
                "5 update with window",
                open == Some(true),
                "windowOpen true",
                &format!("{open:?}"),
            )?;
            println!("ok 5 update with window");

            // 6. Passive update while running in the background: no page waits for anyone.
            self.hub_ok("6 passive update", &["stop"])?;
            self.hub_ok("6 passive update", &["start", "--port", &PORT.to_string()])?;
            self.expect_running("6 passive update", PORT)?;
            let open_before = self.window_open();
            let code = self.setup(&setup, true, PORT)?;
            self.check(
                "6 passive update",
                code == 0,
                "exit code 0",
                &code.to_string(),
            )?;
            self.expect_running("6 passive update", PORT)?;
            let open = self.window_open();
            self.check(
                "6 passive update",
                open == open_before,
                &format!("{open_before:?}"),
                &format!("{open:?}"),
            )?;
            println!("ok 6 passive update");

            // 7. Update while not running: it stays stopped.
            self.hub_ok("7 update while stopped", &["stop"])?;
            let code = self.setup(&setup, false, PORT)?;
            self.check(
                "7 update while stopped",
                code == 0,
                "exit code 0",
                &code.to_string(),
            )?;
            let began = Instant::now();
            while began.elapsed() < Duration::from_secs(15) {
                let (running, _) = self.status(PORT);
                self.check("7 update while stopped", !running, "not running", "running")?;
                std::thread::sleep(Duration::from_secs(1));
            }
            println!("ok 7 update while stopped");

            // 8. Failing after the app was stopped brings it back.
            self.hub_ok(
                "8 failure after stop",
                &["start", "--port", &PORT.to_string()],
            )?;
            self.expect_running("8 failure after stop", PORT)?;
            let pid_before = self.desktop_pid();
            let log_before = self.log_text().len();
            let code = self.setup(&fail_setup, false, PORT)?;
            self.check(
                "8 failure after stop",
                code != 0,
                "a non-zero exit code",
                &code.to_string(),
            )?;
            self.expect_running("8 failure after stop", PORT)?;
            let pid_after = self.desktop_pid();
            self.check(
                "8 failure after stop",
                pid_after != pid_before,
                "another pid",
                &format!("{pid_after:?}"),
            )?;
            let open = self.window_open();
            self.check(
                "8 failure after stop",
                open == Some(false),
                "windowOpen false",
                &format!("{open:?}"),
            )?;
            let log = self.log_text();
            let added = new_lines(&log, log_before);
            self.check(
                "8 failure after stop",
                added.contains("installer: resume"),
                "installer: resume",
                added,
            )?;
            println!("ok 8 failure after stop");

            // 9. The app does not start: the port it must use is held by something that never answers.
            let blocked = 7812;
            let listener = TcpListener::bind(("127.0.0.1", blocked))
                .map_err(|e| format!("cannot listen on {blocked}: {e}"))?;
            let log_before = self.log_text().len();
            let code = self.setup(&setup, false, blocked)?;
            self.check(
                "9 start failure",
                code != 0,
                "a non-zero exit code",
                &code.to_string(),
            )?;
            let log = self.log_text();
            let added = new_lines(&log, log_before);
            self.check(
                "9 start failure",
                added.contains("installer: Alweice Hub did not start. See"),
                "installer: Alweice Hub did not start. See ...",
                added,
            )?;
            if let Some(pid) = self.desktop_pid() {
                self.pids.push(pid);
            }
            self.hub_ok("9 start failure", &["stop"])?;
            drop(listener);
            println!("ok 9 start failure");

            // 10. Uninstall while running.
            self.hub_ok("10 uninstall", &["start", "--port", &PORT.to_string()])?;
            self.expect_running("10 uninstall", PORT)?;
            let pid = self.desktop_pid();
            let uninstaller = self.dir.join("uninstall.exe");
            let args = vec!["/S".to_string(), format!("_?={}", self.dir_str())];
            let code = self.run_installer(&uninstaller, &args, None)?;
            self.check("10 uninstall", code == 0, "exit code 0", &code.to_string())?;
            let alive = pid.is_some_and(is_alive);
            self.check(
                "10 uninstall",
                !alive,
                "the app has ended",
                &format!("pid {pid:?} alive"),
            )?;
            let entry = run_value(&desktop);
            self.check(
                "10 uninstall",
                entry.is_none(),
                "no desktop login item",
                &format!("{entry:?}"),
            )?;
            let npm = run_value(SERVICE);
            self.check(
                "10 uninstall",
                npm.as_deref() == Some("dummy"),
                "npm login item kept",
                &format!("{npm:?}"),
            )?;
            let bin = self.dir.join("bin").to_string_lossy().into_owned();
            let path = user_path();
            let count = path.as_ref().map_or(0, |(v, _)| path_count(v, &bin));
            self.check(
                "10 uninstall",
                count == 0,
                "bin not in PATH",
                &format!("{path:?}"),
            )?;
            self.check(
                "10 uninstall",
                !self.data.join("desktop.json").exists(),
                "desktop.json removed",
                "still there",
            )?;
            self.check(
                "10 uninstall",
                self.data.join("marker.txt").is_file(),
                "marker.txt kept",
                "missing",
            )?;
            self.check(
                "10 uninstall",
                !uninstall_key_exists(),
                "no uninstall key",
                "the key exists",
            )?;
            println!("ok 10 uninstall");

            // 11. The npm version is not refused afterwards.
            let npm_like = self.tmp.join("npm-like");
            std::fs::create_dir_all(&npm_like).map_err(|e| e.to_string())?;
            let copy = npm_like.join("alweice-hub.exe");
            std::fs::copy(self.target.join("release").join("alweice-hub.exe"), &copy)
                .map_err(|e| format!("cannot copy alweice-hub.exe: {e}"))?;
            let mut cmd = Command::new(&copy);
            self.env(&mut cmd);
            let out = cmd
                .args(["status", "--port", "7813"])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| e.to_string())?;
            let all = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            self.check(
                "11 npm after uninstall",
                !all.contains("npm uninstall -g"),
                "no refusal",
                &all,
            )?;
            println!("ok 11 npm after uninstall");
            Ok(())
        }

        /// Uninstalls what is left, then ends every app process this run saw that is still running
        /// as `Alweice Hub.exe` (a pid that exited may since belong to another program).
        fn clean_up(&self) {
            // A failed scenario can leave the app installed, with its bin folder on the PATH.
            let uninstaller = self.dir.join("uninstall.exe");
            if uninstaller.is_file() {
                let args = vec!["/S".to_string(), format!("_?={}", self.dir_str())];
                let _ = self.run_installer(&uninstaller, &args, None);
            }
            let _ = delete_run_value(SERVICE);
            let _ = delete_run_value(&desktop_name());
            for &pid in &self.pids {
                if is_app(pid) {
                    let _ = Command::new("taskkill")
                        .args(["/F", "/PID", &pid.to_string()])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
        }
    }

    fn is_app(pid: u32) -> bool {
        Command::new("tasklist")
            .args([
                "/FI",
                &format!("PID eq {pid}"),
                "/FI",
                "IMAGENAME eq Alweice Hub.exe",
                "/NH",
                "/FO",
                "CSV",
            ])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }

    fn is_alive(pid: u32) -> bool {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }

    fn set_run_value(name: &str, value: &str) -> Result<(), String> {
        windows_registry::CURRENT_USER
            .create(RUN_KEY)
            .and_then(|k| k.set_string(name, value))
            .map_err(|e| format!("cannot write the Run value {name}: {e}"))
    }

    fn delete_run_value(name: &str) -> Result<(), String> {
        windows_registry::CURRENT_USER
            .create(RUN_KEY)
            .and_then(|k| k.remove_value(name))
            .map_err(|e| e.to_string())
    }

    pub fn run(setup: &Path, fail_setup: &Path) -> bool {
        let root = repo_root();
        let tmp = std::env::var_os("RUNNER_TEMP")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let (version, target) = match (versions::workspace_version(&root), dist::target_dir(&root))
        {
            (Ok(v), Ok(t)) => (v, t),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("{e}");
                return false;
            }
        };
        let mut smoke = Smoke {
            setup: setup.to_path_buf(),
            fail_setup: fail_setup.to_path_buf(),
            data: tmp.join("資料 hub"),
            dir: tmp.join("Alweice Hub 測試"),
            tmp,
            version,
            target,
            pids: Vec::new(),
        };
        let result = smoke.scenarios();
        smoke.clean_up();
        match result {
            Ok(()) => {
                println!("installer-smoke: all scenarios passed");
                true
            }
            Err(e) => {
                eprintln!("installer-smoke: {e}");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_only_on_ci_or_when_allowed() {
        assert!(!may_install(None, false));
        assert!(!may_install(Some("false"), false));
        assert!(!may_install(Some(""), false));
        assert!(may_install(Some("true"), false));
        assert!(may_install(None, true));
    }

    #[test]
    fn run_value_of_the_desktop_login_item() {
        assert_eq!(
            expected_run_value(r"C:\t\Alweice Hub 測試", 7811),
            r#""C:\t\Alweice Hub 測試\Alweice Hub.exe" "--background" "--port" "7811""#
        );
    }

    #[test]
    fn path_counts_equal_entries() {
        let dir = r"C:\t\Alweice Hub 測試\bin";
        assert_eq!(path_count(r"C:\x;C:\t\Alweice Hub 測試\bin;;C:\y", dir), 1);
        assert_eq!(path_count(r"C:\x;c:\T\alweice hub 測試\BIN\", dir), 1);
        assert_eq!(path_count(&format!("{dir};{dir}\\"), dir), 2);
        assert_eq!(path_count(r"C:\t\Alweice Hub 測試", dir), 0);
        assert_eq!(path_count("", dir), 0);
    }

    #[test]
    fn unchanged_path_includes_both_missing() {
        let a = Some(("x".to_string(), "ExpandString".to_string()));
        let b = Some(("x".to_string(), "String".to_string()));
        assert!(path_unchanged(&None, &None));
        assert!(path_unchanged(&a, &a.clone()));
        assert!(!path_unchanged(&a, &b), "the type counts");
        assert!(!path_unchanged(&a, &None));
    }

    #[test]
    fn install_dir_is_last_and_unquoted() {
        let args = setup_args(false, 7811, r"C:\t\Alweice Hub 測試");
        assert_eq!(args, vec!["/S", "/PORT=7811", r"/D=C:\t\Alweice Hub 測試"]);
        let args = setup_args(true, 7812, r"C:\d");
        assert_eq!(args, vec!["/P", "/UPDATE", "/PORT=7812", r"/D=C:\d"]);
        assert!(args.iter().all(|a| !a.contains('"')));
    }

    #[test]
    fn lines_added_since() {
        let before = "a\nb\n";
        let after = "a\nb\nc\nd\n";
        assert_eq!(new_lines(after, before.len()), "c\nd\n");
        assert_eq!(new_lines("short", 99), "");
        assert_eq!(last_lines("1\n2\n3\n", 2), "2\n3");
    }

    #[test]
    fn arguments() {
        let o = parse(&[
            "--setup".into(),
            "a.exe".into(),
            "--fail-after-stop-setup".into(),
            "b.exe".into(),
        ])
        .unwrap();
        assert!(!o.allow_install);
        assert_eq!(o.setup.unwrap(), std::path::PathBuf::from("a.exe"));
        assert!(parse(&["--setup".into()]).is_err());
        assert!(parse(&["--nope".into()]).is_err());
    }
}
