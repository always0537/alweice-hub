//! `web install` and `web uninstall` against a fake Release server (`HUB_TEST_RELEASE_BASE`),
//! with this build's executable copied to `<data>/bin/` as an install would, so the core it
//! starts reads `<data>/bin/alweice-web/`. Nothing here touches the OS's settings.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::{APP_DIV, DataDir, VERSION, free_port, http, hub_at, put_installed, text};
use hub_client::testing::fake_release::FakeRelease;

const ARCHIVE: &str = "alweice-web.tar.gz";
const NOT_INSTALLED: &str = "Web app is not installed. Run alweice-hub web install.";

/// A fake Release of `version` with a web app archive and a matching `SHA256SUMS`.
fn release(version: &str) -> FakeRelease {
    let server = FakeRelease::start();
    let tarball = common::web_tarball(version);
    server.put(version, ARCHIVE, &tarball);
    server.put(
        version,
        "SHA256SUMS",
        common::sha256sums(&[(ARCHIVE, &tarball)]).as_bytes(),
    );
    server
}

struct Installed {
    d: DataDir,
    exe: PathBuf,
}

impl Installed {
    fn new(version: Option<&str>) -> Installed {
        let d = DataDir::new();
        let exe = put_installed(&d.path(), version);
        Installed { d, exe }
    }

    fn run(&self, server: &FakeRelease, args: &[&str]) -> Output {
        hub_at(&self.exe, &self.d.path(), args)
            .env("HUB_TEST_RELEASE_BASE", server.base())
            .output()
            .unwrap()
    }

    fn web(&self) -> PathBuf {
        self.d.path().join("bin").join("alweice-web")
    }

    /// `config set port`, then `start` from `bin/`; the port.
    fn start(&self, server: &FakeRelease) -> u16 {
        let port = free_port();
        let out = self.run(server, &["config", "set", "port", &port.to_string()]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let out = self.run(server, &["start"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        port
    }

    fn core_pid(&self) -> u64 {
        common::read_core_json(&self.d.path()).unwrap()["pid"]
            .as_u64()
            .unwrap()
    }
}

fn version_txt(web: &Path) -> String {
    fs::read_to_string(web.join("version.txt"))
        .unwrap()
        .trim()
        .to_string()
}

/// The core started without a web app; `web install` adds it and `web uninstall` takes it away,
/// both without restarting the core.
#[test]
fn install_and_uninstall_while_the_core_runs() {
    let i = Installed::new(None);
    let server = release(VERSION);
    let port = i.start(&server);
    let pid = i.core_pid();
    let resp = http(port, "GET", "/", &[], None);
    assert_eq!((resp.status, resp.body.as_str()), (404, NOT_INSTALLED));

    let out = i.run(&server, &["web", "install"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "Web app installed: http://127.0.0.1:{port}/\n\
             Set a web sign-in password with: alweice-hub password set\n"
        )
    );
    let resp = http(port, "GET", "/", &[], None);
    assert_eq!(resp.status, 200);
    assert!(resp.body.contains(APP_DIV), "{}", resp.body);
    assert_eq!(http(port, "GET", "/assets/x.js", &[], None).status, 200);
    assert_eq!(i.core_pid(), pid);
    assert_eq!(version_txt(&i.web()), VERSION);
    let bin = i.d.path().join("bin");
    let mut left: Vec<String> = fs::read_dir(&bin)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("alweice-web"))
        .collect();
    left.sort();
    assert_eq!(left, ["alweice-web"]);

    // Again: nothing downloaded.
    let requests = server.requests().len();
    let out = i.run(&server, &["web", "install"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Web app is already installed.\n");
    assert_eq!(server.requests().len(), requests);

    let out = i.run(&server, &["web", "uninstall"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Web app removed.\n");
    assert!(!i.web().exists());
    let resp = http(port, "GET", "/", &[], None);
    assert_eq!((resp.status, resp.body.as_str()), (404, NOT_INSTALLED));
    assert_eq!(http(port, "GET", "/api/auth/state", &[], None).status, 200);
    assert_eq!(i.core_pid(), pid);

    let out = i.run(&server, &["web", "uninstall"]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "Web app is not installed.\n");
}

#[test]
fn an_older_web_app_is_replaced() {
    let i = Installed::new(None);
    let server = release(VERSION);
    fs::create_dir_all(i.web()).unwrap();
    fs::write(i.web().join("index.html"), "old").unwrap();
    fs::write(i.web().join("old.js"), "old").unwrap();
    fs::write(i.web().join("version.txt"), "0.0.1\n").unwrap();
    let out = i.run(&server, &["web", "install"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(version_txt(&i.web()), VERSION);
    assert!(!i.web().join("old.js").exists());
    assert!(i.web().join("assets").join("x.js").is_file());
}

#[test]
fn a_checksum_mismatch_changes_nothing() {
    let i = Installed::new(None);
    let server = release(VERSION);
    server.put(
        VERSION,
        "SHA256SUMS",
        format!("{}  {ARCHIVE}\n", "0".repeat(64)).as_bytes(),
    );
    fs::create_dir_all(i.web()).unwrap();
    fs::write(i.web().join("index.html"), "old").unwrap();
    fs::write(i.web().join("version.txt"), "0.0.1\n").unwrap();
    let out = i.run(&server, &["web", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!("Checksum mismatch: {ARCHIVE}")
    );
    assert_eq!(
        fs::read_to_string(i.web().join("index.html")).unwrap(),
        "old"
    );
    assert_eq!(version_txt(&i.web()), "0.0.1");
    let names: Vec<String> = fs::read_dir(i.d.path().join("bin"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("alweice-web"))
        .collect();
    assert_eq!(names, ["alweice-web"]);
}

#[test]
fn a_download_that_fails_changes_nothing() {
    let i = Installed::new(None);
    let server = release(VERSION);
    server.not_found(VERSION, ARCHIVE);
    let out = i.run(&server, &["web", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("answered HTTP 404"),
        "{}",
        text(&out.stderr)
    );
    assert!(!i.web().exists());
}

/// The CLI is another version than the running core: refused, nothing downloaded.
#[test]
fn a_core_of_another_version_is_refused() {
    let i = Installed::new(None);
    let server = release("0.0.9");
    i.start(&server);
    // The core keeps the version it started with; the CLI now says 0.0.9.
    common::set_test_version(&i.exe, Some("0.0.9"));
    let out = i.run(&server, &["web", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        "This CLI and the running core are different versions; run alweice-hub restart first."
    );
    assert!(server.requests().is_empty());
    assert!(!i.web().exists());
    common::set_test_version(&i.exe, None);
}

#[test]
fn only_one_at_a_time() {
    let i = Installed::new(None);
    let server = release(VERSION);
    let _held = hub_client::install_lock::acquire(&i.d.path()).unwrap();
    for args in [["web", "install"], ["web", "uninstall"]] {
        let out = i.run(&server, &args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            text(&out.stderr).trim(),
            "Another install or uninstall is running. Try again when it finishes.",
            "{args:?}"
        );
    }
    assert!(server.requests().is_empty());
    assert!(!i.web().exists());
}

#[test]
fn web_install_needs_the_installed_executable() {
    let d = DataDir::new();
    let server = release(VERSION);
    let out = common::hub(&d.path(), &["web", "install"])
        .env("HUB_TEST_RELEASE_BASE", server.base())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "Install Alweice Hub first: {} does not exist.",
            common::installed_exe(&d.path()).display()
        )
    );
    assert!(server.requests().is_empty());
}

/// `--version` and `GET /api/hub` follow `.test-version`.
#[test]
fn the_test_version_file_sets_the_version() {
    let i = Installed::new(Some("0.0.7"));
    let server = release("0.0.7");
    let out = i.run(&server, &["--version"]);
    assert_eq!(text(&out.stdout).trim(), "alweice-hub 0.0.7");
    let port = i.start(&server);
    let token = fs::read_to_string(i.d.path().join("token")).unwrap();
    let auth = format!("Bearer {}", token.trim());
    let resp = http(port, "GET", "/api/hub", &[("Authorization", &auth)], None);
    assert_eq!(resp.json()["version"], "0.0.7");
    let out = i.run(&server, &["status", "--json"]);
    let status: serde_json::Value = serde_json::from_str(text(&out.stdout).trim()).unwrap();
    assert_eq!(status["version"], "0.0.7");
    assert_eq!(status["runningVersion"], "0.0.7");
}

/// The installed version (`bin/VERSION`) is another than this CLI's: refused, nothing
/// downloaded, also with the core stopped.
#[test]
fn an_installed_core_of_another_version_is_refused() {
    let i = Installed::new(None);
    let server = release(VERSION);
    fs::write(i.d.path().join("bin").join("VERSION"), "0.0.1\n").unwrap();
    let out = i.run(&server, &["web", "install"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "This CLI is {VERSION} but the installed Alweice Hub is 0.0.1; use the installed \
             alweice-hub, or run the install command again first."
        )
    );
    assert!(server.requests().is_empty());
    assert!(!i.web().exists());
}

/// Nothing installed at all: `web uninstall` says so and makes no data folder.
#[test]
fn web_uninstall_without_a_data_folder_makes_none() {
    let d = DataDir::new();
    let out = d.run(&["web", "uninstall"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Web app is not installed.\n");
    assert!(!d.path().exists());
}
