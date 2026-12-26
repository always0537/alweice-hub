//! `alweice-hub update` end to end, as processes, in the environment of `tests/install.rs`
//! (`common::install_env`): this test build with two sets of sidecar files plays the old
//! version `0.0.1` and the new version `0.0.2`. `install` puts 0.0.1 in place, pointed at a fake
//! Release server and a test key made when the test runs (`hub_client::testing::signer`); the
//! server publishes 0.0.2, signed (`common::update_env`); the installed executable runs `update`.
//! Four cases: success without a running core, success with a running core and the web app, a new
//! version that upgrades the database and then does not start (rolled back), and a release
//! signed with another key (refused). With `--result-file`: what a new version that does not
//! start leaves there, rolled back or not. With `--background`: the update outlives the core it
//! replaces (on Linux the core runs in its user service) and the new core says how it ended.
//!
//! Every test here installs, so registers login start and changes PATH (Windows registry, Linux
//! systemd) under test names: they are `#[ignore]` and do nothing unless `HUB_TEST_REAL_OS=1`:
//!
//! ```text
//! HUB_TEST_REAL_OS=1 cargo nextest run -p hub-cli --features test-hooks --test update --run-ignored only
//! ```

#![cfg(feature = "test-hooks")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Output;
use std::time::{Duration, Instant};

use common::install_env::{self, Env, real_os, run_timed};
use common::update_env;
use common::{free_port, sidecar, text, try_http};
use hub_client::testing::signer::TestSigner;
use serde_json::Value;

/// An install environment and the key the installed versions trust.
struct Release {
    env: Env,
    key: TestSigner,
}

impl Release {
    fn new() -> Release {
        Release {
            env: Env::new(),
            key: TestSigner::from_seed([1; 32]),
        }
    }

    /// Publishes `version` signed by `signer`, with the sidecars a new version carries: the
    /// fake server's `latest.json`, the trusted key (whichever key signs this time), and an
    /// empty file for each ending in `extra_sidecars`. All of them are in the signed
    /// `SHA256SUMS`.
    fn publish_new(&self, version: &str, signer: &TestSigner, extra_sidecars: &[&str]) {
        let latest_url = self.env.server.latest_url();
        let key = self.key.public_key_hex();
        let mut extra: Vec<(String, Vec<u8>)> = vec![
            (
                update_env::sidecar_asset("test-latest-url"),
                latest_url.into_bytes(),
            ),
            (
                update_env::sidecar_asset("test-update-key"),
                key.into_bytes(),
            ),
        ];
        for e in extra_sidecars {
            extra.push((update_env::sidecar_asset(e), Vec::new()));
        }
        let extra: Vec<(&str, &[u8])> = extra
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        update_env::publish(&self.env.server, signer, version, true, &extra);
    }

    /// Installs 0.0.1 on a free port, pointed at the fake server and the trusted key; the core
    /// runs.
    fn install_old(&self, with_web: bool) {
        let e = &self.env;
        e.publish_web("0.0.1");
        let exe = e.downloaded("0.0.1", false);
        update_env::point_at(&exe, &e.server, &self.key);
        let port = free_port().to_string();
        let mut args = vec!["--port", port.as_str()];
        if with_web {
            args.push("--with-web");
        }
        e.install(&exe, &args);
        assert_eq!(e.installed_version(), "0.0.1");
        assert!(sidecar(&e.exe(), "test-latest-url").is_file());
        assert!(sidecar(&e.exe(), "test-update-key").is_file());
    }

    /// `update` run as the installed executable. Its temp folder is inside the test folder, so
    /// the copy Windows' `cleanup --wait` runs from stays there.
    fn update(&self) -> Output {
        self.update_with(&["update"])
    }

    /// `update <args>`, as `update` runs it.
    fn update_with(&self, args: &[&str]) -> Output {
        let temp = self.env.tmp.join("temp");
        fs::create_dir_all(&temp).unwrap();
        let mut cmd = self.env.cmd(&self.env.exe(), args);
        cmd.env("TEMP", &temp)
            .env("TMP", &temp)
            .env("TMPDIR", &temp);
        run_timed(cmd)
    }

    /// A command of the installed executable, expected to succeed.
    fn run_ok(&self, args: &[&str]) -> Output {
        let out = self.env.run(&self.env.exe(), args);
        check_ok(&out);
        out
    }

    /// Every file under `bin/`: relative path → bytes.
    fn bin_snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let bin = self.env.bin();
        common::files_under(&bin)
            .into_iter()
            .map(|p| {
                let bytes = fs::read(&p).unwrap();
                (p.strip_prefix(&bin).unwrap().to_path_buf(), bytes)
            })
            .collect()
    }

    fn db_bytes(&self) -> Vec<u8> {
        fs::read(self.env.data().join("hub.db")).unwrap()
    }

    fn update_dir(&self) -> PathBuf {
        self.env.data().join("update")
    }

    fn result_file(&self) -> PathBuf {
        self.env.data().join("update-result.json")
    }

    /// `update --result-file <data folder>/update-result.json`, and what it left there.
    fn update_recorded(&self) -> (Output, Value) {
        let file = self.result_file();
        let out = self.update_with(&["update", "--result-file", file.to_str().unwrap()]);
        let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let found = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        (out, found)
    }

    /// `bin/alweice-hub(.exe).old`: on Windows, the `update` that just ran, removed by its
    /// cleanup process after it ended.
    fn old_exe(&self) -> PathBuf {
        sidecar(&self.env.exe(), "old")
    }
}

/// stdout and stderr together.
fn all_output(out: &Output) -> String {
    format!("{}{}", text(&out.stdout), text(&out.stderr))
}

/// `update`'s output, for the assertion messages.
fn shown(out: &Output) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    )
}

fn check_ok(out: &Output) {
    assert!(out.status.success(), "{}", shown(out));
}

/// Success while the core is not running: the new version answers `--version` and is not
/// started; the database and the settings stay as they were.
#[test]
#[ignore]
fn update_without_a_running_core() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(false);
    r.run_ok(&["config", "set", "update-check", "off"]);
    r.run_ok(&["config", "add", "proxy-origins", "https://a.example.ts.net"]);
    r.run_ok(&["stop"]);
    let db = r.db_bytes();
    let config = fs::read(e.data().join("config.json")).unwrap();
    r.publish_new("0.0.2", &r.key, &[]);

    let out = r.update();
    let why = shown(&out);
    assert_eq!(out.status.code(), Some(0), "{why}");
    assert!(
        text(&out.stdout).contains("Updated Alweice Hub from 0.0.1 to 0.0.2."),
        "{why}"
    );
    assert_eq!(e.installed_version(), "0.0.2", "{why}");
    let status = e.status();
    assert_eq!(status["running"], false, "{status}\n{why}");
    assert_eq!(status["version"], "0.0.2", "{status}\n{why}");
    assert!(r.db_bytes() == db, "hub.db changed\n{why}");
    assert!(
        fs::read(e.data().join("config.json")).unwrap() == config,
        "config.json changed\n{why}"
    );
    let check = r.run_ok(&["config", "get", "update-check"]);
    assert_eq!(text(&check.stdout).trim(), "off", "{why}");
    let origins = r.run_ok(&["config", "get", "proxy-origins"]);
    assert_eq!(text(&origins.stdout), "https://a.example.ts.net\n", "{why}");
    assert!(!r.update_dir().exists(), "{why}");
    assert_eq!(
        install_env::db_backups(&e.data()),
        Vec::<String>::new(),
        "{why}"
    );
    assert!(e.wait_gone(&r.old_exe()), "{why}");
    assert_eq!(e.olds(), Vec::<String>::new(), "{why}");
}

/// Success while the core runs with the web app: the new version runs in its place, the web app
/// is the new one, and only one core is left.
#[test]
#[ignore]
fn update_replaces_a_running_core_and_the_web_app() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(true);
    let web_version = || {
        fs::read_to_string(e.bin().join("alweice-web").join("version.txt"))
            .unwrap()
            .trim()
            .to_string()
    };
    assert_eq!(web_version(), "0.0.1");
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    let config = fs::read(e.data().join("config.json")).unwrap();
    let old_core = common::read_core_json(&e.data()).expect("core.json");
    let old_pid = old_core["pid"].as_u64().unwrap() as u32;
    let old_started = old_core["startedAt"].as_u64().unwrap();
    r.publish_new("0.0.2", &r.key, &[]);

    let out = r.update();
    let why = shown(&out);
    assert_eq!(out.status.code(), Some(0), "{why}");
    assert!(
        text(&out.stdout).contains("Updated Alweice Hub from 0.0.1 to 0.0.2."),
        "{why}"
    );
    let status = e.status();
    assert_eq!(status["runningVersion"], "0.0.2", "{status}\n{why}");
    assert_eq!(status["version"], "0.0.2", "{status}\n{why}");
    assert_eq!(e.installed_version(), "0.0.2", "{why}");
    assert_eq!(web_version(), "0.0.2", "{why}");
    assert!(
        fs::read(e.data().join("config.json")).unwrap() == config,
        "config.json changed\n{why}"
    );
    assert!(e.login_start(), "{why}");
    assert!(!r.update_dir().exists(), "{why}");
    assert_eq!(
        install_env::db_backups(&e.data()),
        Vec::<String>::new(),
        "{why}"
    );
    assert!(e.wait_gone(&r.old_exe()), "{why}");
    assert_eq!(e.olds(), Vec::<String>::new(), "{why}");

    // One core: core.json names a new process, and the old one is gone (a reused pid has
    // another creation time).
    let new_core = common::read_core_json(&e.data()).expect("core.json");
    assert_ne!(new_core["pid"].as_u64(), Some(old_pid as u64), "{why}");
    let old_alive = hub_platform::native()
        .process_started_at(old_pid)
        .is_some_and(|t| t.abs_diff(old_started) <= 1000);
    assert!(!old_alive, "the old core still runs\n{why}");
}

/// A new version that upgrades the database and then does not start: the old version and its
/// database are put back, and the old core runs again.
#[test]
#[ignore]
fn a_new_version_that_bumps_the_database_is_rolled_back() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(false);
    r.run_ok(&["stop"]);
    let before = r.db_bytes();
    // The byte comparison holds only if starting and stopping the same version leaves hub.db
    // as it was.
    r.run_ok(&["start"]);
    assert_eq!(e.status()["running"], true);
    r.run_ok(&["stop"]);
    assert!(r.db_bytes() == before, "a start and stop changed hub.db");
    // `.test-bump-db` acts only in a new core that starts, so the old one must run.
    r.run_ok(&["start"]);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    r.publish_new("0.0.2", &r.key, &["test-bump-db"]);

    let out = r.update();
    let why = shown(&out);
    let all = all_output(&out);
    assert_eq!(out.status.code(), Some(1), "{why}");
    assert!(all.contains("Update failed at start: "), "{why}");
    assert!(all.contains("Kept 0.0.1."), "{why}");
    assert!(!all.contains("Could not go back"), "{why}");
    // The old core starts only after hub.db was put back.
    let status = e.status();
    assert_eq!(status["running"], true, "{status}\n{why}");
    assert_eq!(status["runningVersion"], "0.0.1", "{status}\n{why}");
    assert_eq!(e.installed_version(), "0.0.1", "{why}");
    assert!(!sidecar(&e.exe(), "test-bump-db").exists(), "{why}");
    assert_eq!(
        install_env::db_backups(&e.data()),
        Vec::<String>::new(),
        "{why}"
    );
    assert!(!r.update_dir().exists(), "{why}");
    assert_eq!(e.olds(), Vec::<String>::new(), "{why}");
    r.run_ok(&["stop"]);
    assert!(
        r.db_bytes() == before,
        "hub.db is not the one before\n{why}"
    );
}

/// A release signed with a key the installed version does not trust: refused before anything
/// changes.
#[test]
#[ignore]
fn a_release_signed_with_another_key_is_refused() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(false);
    r.run_ok(&["stop"]);
    let bin = r.bin_snapshot();
    let db = r.db_bytes();
    // Signed with another key; the new version's `.test-update-key` is still the trusted one.
    let other = TestSigner::from_seed([2; 32]);
    r.publish_new("0.0.2", &other, &[]);

    let out = r.update();
    let why = shown(&out);
    let all = all_output(&out);
    assert_eq!(out.status.code(), Some(1), "{why}");
    assert!(all.contains("Update failed at verify: "), "{why}");
    assert!(
        all.contains("The signature in SHA256SUMS.sig does not match SHA256SUMS"),
        "{why}"
    );
    assert!(
        all.lines().any(|l| l.trim()
            == "If the signing key was changed recently, run the install command again."),
        "{why}"
    );
    assert!(r.bin_snapshot() == bin, "bin/ changed\n{why}");
    assert!(r.db_bytes() == db, "hub.db changed\n{why}");
    assert!(!r.update_dir().exists(), "{why}");
    assert_eq!(e.status()["running"], false, "{why}");
    assert_eq!(e.installed_version(), "0.0.1", "{why}");
}

/// A new version that does not start, with `--result-file`: `install --update` records the step,
/// what it printed with `Kept 0.0.1.`, and the version kept; the old core runs again.
#[test]
#[ignore]
fn a_rolled_back_update_is_recorded() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(false);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    r.publish_new("0.0.2", &r.key, &["test-fail-serve"]);

    let (out, found) = r.update_recorded();
    let why = format!("{}\nresult: {found}", shown(&out));
    assert_eq!(out.status.code(), Some(1), "{why}");
    assert_eq!(found["status"], "failed", "{why}");
    let step = found["step"].as_str().unwrap_or_default();
    assert!(step == "start" || step == "verify", "{why}");
    let message = found["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with(&format!("Update failed at {step}: ")),
        "{why}"
    );
    assert!(message.contains("Kept 0.0.1."), "{why}");
    assert_eq!(message.lines().count(), 1, "{why}");
    let log = e.data().join("logs").join("core.log");
    assert_eq!(found["log"], log.display().to_string(), "{why}");
    assert_eq!(found["kept"], "0.0.1", "{why}");
    assert_eq!(found["rollbackFailed"], false, "{why}");
    assert_eq!(e.status()["runningVersion"], "0.0.1", "{why}");
}

/// The same, when the old core cannot start again either: the rollback failed, nothing is
/// kept, and the message ends with the repair line.
#[test]
#[ignore]
fn a_rollback_that_failed_is_recorded() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(false);
    fs::write(sidecar(&e.exe(), "test-fail-serve"), "").unwrap();
    r.publish_new("0.0.2", &r.key, &["test-fail-serve"]);

    let (out, found) = r.update_recorded();
    let why = format!("{}\nresult: {found}", shown(&out));
    assert_eq!(out.status.code(), Some(1), "{why}");
    assert_eq!(found["status"], "failed", "{why}");
    assert_eq!(found["rollbackFailed"], true, "{why}");
    assert_eq!(found["kept"], Value::Null, "{why}");
    let message = found["message"].as_str().unwrap_or_default();
    assert_eq!(
        message.lines().last(),
        Some("Could not go back to 0.0.1; run the install command again to repair."),
        "{why}"
    );
    assert!(!message.contains("Kept"), "{why}");
}

/// `update --background` while the core runs: the update it starts stops that core and outlives
/// it, the new version runs, and the core reports the result as `done`.
#[test]
#[ignore]
fn an_update_in_the_background_replaces_the_running_core() {
    if !real_os() {
        return;
    }
    let r = Release::new();
    let e = &r.env;
    r.install_old(true);
    let before = e.status();
    assert_eq!(before["runningVersion"], "0.0.1");
    let port = u16::try_from(before["port"].as_u64().unwrap()).unwrap();
    r.publish_new("0.0.2", &r.key, &[]);

    let out = r.update_with(&["update", "--background"]);
    let why = shown(&out);
    assert_eq!(out.status.code(), Some(0), "{why}");
    let first: Value = serde_json::from_str(text(&out.stdout).trim()).unwrap();
    assert!(
        first["status"] == "running" || first["status"] == "done",
        "{first}\n{why}"
    );

    // Asked of the core, not read from the result file: the new core deletes the file as soon as
    // it has read the result, which can be before this test looks again. The core keeps the
    // result. Until then there is the old core (`null`: it did not start this update), no core,
    // and the new one following the update (`running`).
    //
    // Every core makes its own token, and writes it before it listens: read for each request.
    let token = || fs::read_to_string(e.data().join("token")).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(120);
    let found = loop {
        let used = token();
        let answer = try_http(
            port,
            "GET",
            "/api/hub/update",
            &[("Authorization", &format!("Bearer {}", used.trim()))],
            None,
        );
        let seen = match answer {
            // The new core started between reading the token and asking.
            Ok(a) if a.status != 200 && token() != used => a.body,
            Ok(a) => {
                assert_eq!(a.status, 200, "{}\n{why}", a.body);
                match serde_json::from_str::<Value>(&a.body) {
                    Ok(found) if !found.is_null() && found["status"] != "running" => break found,
                    Ok(found) => found.to_string(),
                    // A core that stopped while it answered.
                    Err(e) => format!("{e}: {:?}", a.body),
                }
            }
            Err(e) => e.to_string(),
        };
        assert!(Instant::now() < deadline, "still {seen} after 120 s\n{why}");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(
        found,
        serde_json::json!({"status":"done","from":"0.0.1","to":"0.0.2"}),
        "{why}"
    );
    let status = e.status();
    assert_eq!(status["runningVersion"], "0.0.2", "{status}");
    assert_eq!(e.installed_version(), "0.0.2");
    assert!(e.wait_gone(&r.old_exe()));
    assert_eq!(e.olds(), Vec::<String>::new());
}
