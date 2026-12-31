#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use common::install_env::{Env, real_os, run_timed};
use common::update_env;
use common::{DataDir, files_under, hub_at, installed_exe, put_installed, text};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;
use serde_json::{Value, json};

const OLD_RESULT: &str = r#"{"status":"done","from":"0.0.0","to":"0.0.1"}"#;

fn result(file: &Path) -> Value {
    let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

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

fn installed_0_0_1(e: &Env) {
    put_installed(&e.data(), Some("0.0.1"));
    fs::write(e.bin().join("VERSION"), "0.0.1\n").unwrap();
}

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

struct Setup {
    data: DataDir,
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
        Setup { data, server }
    }

    fn d(&self) -> PathBuf {
        self.data.path()
    }

    fn result_file(&self) -> PathBuf {
        self.d().join("update-result.json")
    }

    fn background_as(&self, exe: &Path) -> Output {
        hub_at(exe, &self.d(), &["update", "--background"])
            .env("HUB_TEST_RELEASE_BASE", self.server.base())
            .env("HUB_TEST_NO_SYSTEMD", "1")
            .output()
            .unwrap()
    }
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

fn ended_of(file: &Path) -> Value {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let seen = fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        match seen {
            Some(found) if found["status"] != "running" => return found,
            _ => assert!(Instant::now() < deadline, "still {seen:?} after 120 s"),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn first_line(out: &Output) -> Value {
    exit_ok(out);
    serde_json::from_str(text(&out.stdout).trim()).unwrap()
}

fn core_pid(data: &Path) -> u64 {
    common::read_core_json(data).expect("core.json")["pid"]
        .as_u64()
        .unwrap()
}

const PREPARE: &[&str] = &["update", "--background", "--prepare", "--by", "web"];
const INSTALL: &[&str] = &[
    "update",
    "--background",
    "--prepared",
    "0.0.2",
    "--by",
    "web",
];

fn ready() -> Value {
    json!({"status": "ready", "to": "0.0.2", "by": "web"})
}

#[test]
#[ignore]
fn an_update_prepared_and_then_installed() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let run = |exe: &Path, args: &[&str]| {
        let mut cmd = e.cmd(exe, args);
        cmd.env("HUB_TEST_NO_SYSTEMD", "1");
        run_timed(cmd)
    };
    let signer = TestSigner::from_seed([1; 32]);
    let first = e.downloaded("0.0.1", false);
    update_env::point_at(&first, &e.server, &signer);
    e.publish_web("0.0.1");
    let port = common::free_port().to_string();
    exit_ok(&run(&first, &["install", "--port", &port, "--with-web"]));
    update_env::publish(&e.server, &signer, "0.0.2", true, &[]);
    let pid = core_pid(&e.data());
    let file = e.data().join("update-result.json");
    let kept = e.data().join("update-ready");

    let first = first_line(&run(&e.exe(), PREPARE));
    assert_eq!(first["status"], "running", "{first}");
    assert_eq!(first["phase"], "preparing", "{first}");
    assert_eq!(first["by"], "web", "{first}");
    assert_eq!(ended_of(&file), ready());
    assert!(hub_client::install_lock::acquire(&e.data()).is_ok());
    for name in [
        update_env::asset(),
        update_env::ARCHIVE,
        "SHA256SUMS",
        "SHA256SUMS.sig",
    ] {
        assert!(kept.join(name).is_file(), "{name}");
    }
    assert_eq!(core_pid(&e.data()), pid);
    assert_eq!(e.status()["runningVersion"], "0.0.1");

    let first = first_line(&run(&e.exe(), INSTALL));
    assert_eq!(first["status"], "running", "{first}");
    assert_eq!(first["phase"], Value::Null, "{first}");
    assert_eq!(
        ended_of(&file),
        json!({"status": "done", "from": "0.0.1", "to": "0.0.2", "by": "web"})
    );
    assert_eq!(e.status()["runningVersion"], "0.0.2");
    let web = e.bin().join("alweice-web").join("version.txt");
    assert_eq!(fs::read_to_string(web).unwrap().trim(), "0.0.2");
    assert!(!kept.exists());
}

#[test]
fn what_was_changed_since_is_not_installed() {
    let s = Setup::new();
    let signer = TestSigner::from_seed([1; 32]);
    update_env::publish(&s.server, &signer, "0.0.2", false, &[]);
    let run = |args: &[&str]| {
        let out = hub_at(&installed_exe(&s.d()), &s.d(), args)
            .env("HUB_TEST_RELEASE_BASE", s.server.base())
            .env("HUB_TEST_NO_SYSTEMD", "1")
            .output()
            .unwrap();
        exit_ok(&out);
    };
    run(&["config", "set", "port", &common::free_port().to_string()]);
    run(&["start"]);
    let pid = core_pid(&s.d());
    let _ = fs::remove_file(s.result_file());

    run(PREPARE);
    assert_eq!(ended_of(&s.result_file()), ready());
    let kept = s.d().join("update-ready");
    let mut changed = fs::OpenOptions::new()
        .append(true)
        .open(kept.join(update_env::asset()))
        .unwrap();
    changed.write_all(b"changed").unwrap();
    drop(changed);

    run(INSTALL);
    let found = ended_of(&s.result_file());
    assert_eq!(found["status"], "failed", "{found}");
    assert_eq!(found["step"], "verify", "{found}");
    assert_eq!(found["by"], "web", "{found}");
    let why = format!("Checksum mismatch: {}", update_env::asset());
    assert!(found["message"].as_str().unwrap().contains(&why), "{found}");
    assert_eq!(core_pid(&s.d()), pid);
    let is_alive = hub_platform::native().is_alive(u32::try_from(pid).unwrap());
    assert!(is_alive);
    assert!(!kept.exists());
}
