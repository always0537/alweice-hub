//! The environment of the tests that run `install` as a process: a data folder, a fake home,
//! test names for login start and PATH (`AlweiceHubTest-<n>`, `alweice-hub-test-<n>`,
//! `AlweiceHubTestPath-<n>`), a fake Release server, and a cleanup that removes what they
//! registered, also when a test fails. Shared by every test file that installs; everything is
//! `pub` so the next one uses it as it is.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hub_client::testing::fake_release::FakeRelease;

use super::{DataDir, VERSION, exe_at, sidecar, text};

pub const ARCHIVE: &str = "alweice-web.tar.gz";

/// Whether the tests that touch the real OS (login start, PATH) run: `HUB_TEST_REAL_OS=1`.
pub fn real_os() -> bool {
    std::env::var("HUB_TEST_REAL_OS").as_deref() == Ok("1")
}

/// Unique per test: tests in one process start within the same clock tick (100 ns on Windows),
/// so a counter tells them apart.
pub fn suffix() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{nanos}-{n}", std::process::id())
}

/// Runs `cmd` with piped output and fails the test when it has not ended, and closed its
/// stdout and stderr, within 120 s: a background core that kept the caller's pipe would hold it
/// open.
pub fn run_timed(mut cmd: Command) -> Output {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = super::spawn_busy_retried(&mut cmd);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    rx.recv_timeout(Duration::from_secs(120))
        .expect("the command or something it started kept its output open")
        .unwrap()
}

/// The `hub.db` backups (`hub.db.bak`, `hub.db-wal.bak`, `hub.db.bak-none`, and each with
/// `.part`) in `data`, sorted.
pub fn db_backups(data: &Path) -> Vec<String> {
    const NAMES: [&str; 6] = [
        "hub.db.bak",
        "hub.db-wal.bak",
        "hub.db.bak-none",
        "hub.db.bak.part",
        "hub.db-wal.bak.part",
        "hub.db.bak-none.part",
    ];
    let mut found: Vec<String> = fs::read_dir(data)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| NAMES.contains(&n.as_str()))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// One install: a data folder, a fake home, test names, a fake Release server, and a cleanup
/// that stops the core and removes login start and the PATH value.
pub struct Env {
    pub names: Names,
    pub tmp: PathBuf,
    pub server: FakeRelease,
    pub d: DataDir,
}

#[derive(Clone)]
pub struct Names {
    pub run_value: String,
    pub service: String,
    pub path_value: String,
}

impl Env {
    pub fn new() -> Env {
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

    pub fn data(&self) -> PathBuf {
        self.d.path()
    }

    pub fn home(&self) -> PathBuf {
        self.tmp.join("home")
    }

    pub fn bin(&self) -> PathBuf {
        self.data().join("bin")
    }

    pub fn exe(&self) -> PathBuf {
        super::installed_exe(&self.data())
    }

    /// Serves the web app archive of `version`.
    pub fn publish_web(&self, version: &str) {
        let tarball = super::web_tarball(version);
        self.server.put(version, ARCHIVE, &tarball);
        self.server.put(
            version,
            "SHA256SUMS",
            super::sha256sums(&[(ARCHIVE, &tarball)]).as_bytes(),
        );
    }

    /// A downloaded executable, as the script leaves it in its temporary folder: this build,
    /// with `version` in `.test-version` and, when `fail_serve`, a `.test-fail-serve`.
    pub fn downloaded(&self, version: &str, fail_serve: bool) -> PathBuf {
        if fail_serve {
            self.downloaded_with(version, &["test-fail-serve"])
        } else {
            self.downloaded_with(version, &[])
        }
    }

    /// Like `downloaded`, with an empty sidecar file for each ending in `sidecars` (without the
    /// leading dot, as `common::sidecar` takes it: `&["test-bump-db"]`). Each combination gets
    /// its own folder.
    pub fn downloaded_with(&self, version: &str, sidecars: &[&str]) -> PathBuf {
        let mut name = format!("download-{version}");
        for s in sidecars {
            name.push('-');
            name.push_str(s);
        }
        let dir = self.tmp.join(name);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(format!("alweice-hub-test{}", std::env::consts::EXE_SUFFIX));
        super::copy_this_build(&exe);
        if version != VERSION {
            super::set_test_version(&exe, Some(version));
        }
        for s in sidecars {
            fs::write(sidecar(&exe, s), "").unwrap();
        }
        exe
    }

    /// `<exe> <args>` with this install's folder, home, names and Release server.
    pub fn cmd(&self, exe: &Path, args: &[&str]) -> Command {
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

    pub fn run(&self, exe: &Path, args: &[&str]) -> Output {
        run_timed(self.cmd(exe, args))
    }

    /// `install <args>` run as `exe`, expected to succeed.
    pub fn install(&self, exe: &Path, args: &[&str]) -> Output {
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
    pub fn status(&self) -> serde_json::Value {
        let out = self.run(&self.exe(), &["status", "--json"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        serde_json::from_str(text(&out.stdout).trim()).unwrap()
    }

    pub fn config(&self) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(self.data().join("config.json")).unwrap()).unwrap()
    }

    pub fn installed_version(&self) -> String {
        fs::read_to_string(self.bin().join("VERSION"))
            .unwrap()
            .trim()
            .to_string()
    }

    /// The `*.old` entries left in `bin/`.
    pub fn olds(&self) -> Vec<String> {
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
    pub fn on_path(&self) -> bool {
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
    pub fn login_start(&self) -> bool {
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
    pub fn wait_gone(&self, path: &Path) -> bool {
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

/// Waits up to 10 s for the lock this process held on `lock_file` to be gone once dropped.
///
/// On Linux the lock (`flock`) belongs to the open file, not to the process, and every child
/// that another test's thread starts while the file is open gets a copy of it until it runs its
/// program (the copy is close-on-exec). Under load that moment can outlast the drop, so the lock
/// is still held when the next command asks for it. `/proc/locks` lists the lock (device and
/// inode of the file) as long as any copy holds it. Elsewhere dropping lets go at once.
pub fn wait_lock_let_go(lock_file: &Path) {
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
