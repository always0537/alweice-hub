//! `start` and `status`.

mod common;

use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use common::{BACKGROUND, CLI, Hub, stderr, stdout, write_desktop_json};
use hub_core::Probe;
use hub_platform::Platform;

/// What `start` runs from the copy (`alweice-hub` on Linux).
fn background_name() -> &'static str {
    Platform::native().paths.background_exe_name()
}

fn file_name(exe: &str) -> &str {
    Path::new(exe).file_name().unwrap().to_str().unwrap()
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `start --port <port>` with `exe` (default: the built CLI); tracks the core it started.
fn start(hub: &Hub, exe: Option<&Path>, extra_env: &[(&str, &str)]) -> std::process::Output {
    let out = hub.cmd_env(exe, &["start", "--port", &hub.port_str()], extra_env);
    if out.status.success()
        && let Some(pid) = hub.status_json()["pid"].as_u64()
    {
        hub.track(pid as u32);
    }
    out
}

fn core_pid(hub: &Hub) -> u32 {
    hub.status_json()["pid"].as_u64().expect("no pid") as u32
}

#[test]
fn status_json_when_stopped() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["status", "--json", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert_eq!(text.trim_end().lines().count(), 1, "{text}");
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["state"], "stopped");
    for key in ["runningVersion", "runningApi", "pid", "runningExecPath"] {
        assert!(v.get(key).is_none(), "{key} in {v}");
    }
    assert_eq!(v["autostart"], false);
    assert!(v["launcher"].is_null());
    assert!(hub.data_dir.join("runtime").join("0.2.0").is_dir());
}

#[test]
fn status_text_when_stopped() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["status", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert!(
        text.starts_with("Alweice Hub 0.2.0\nRunning:   no\nAt login:  no\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!("Data:      {}", hub.data_dir.display())),
        "{text}"
    );
}

#[test]
fn start_runs_the_runtime_copy_detached() {
    let hub = Hub::new();
    let out = start(&hub, None, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out).trim_end(),
        format!("Running: http://127.0.0.1:{}", hub.port)
    );
    let v = hub.status_json();
    assert_eq!(v["state"], "running");
    let exec = PathBuf::from(v["runningExecPath"].as_str().unwrap());
    let want = hub
        .data_dir
        .join("runtime")
        .join("0.2.0")
        .join(background_name());
    assert_eq!(canon(&exec), canon(&want));
    assert!(Platform::native().processes.is_alive(core_pid(&hub)));

    let again = hub.cmd(None, &["start", "--port", &hub.port_str()]);
    assert_eq!(again.status.code(), Some(0));
    assert!(
        stdout(&again).starts_with("Already running"),
        "{}",
        stdout(&again)
    );
}

#[test]
fn start_does_not_hold_the_callers_pipe() {
    let hub = Hub::new();
    let mut child = hub.spawn(None, &["start", "--port", &hub.port_str()], &[]);
    let mut pipe = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = pipe.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let text = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("start's stdout did not reach EOF within 30 s");
    let _ = child.wait();
    assert!(text.starts_with("Running: "), "{text}");
    hub.track(core_pid(&hub));
}

#[test]
fn start_on_a_taken_port_fails() {
    let hub = Hub::new();
    let _taken = TcpListener::bind(("127.0.0.1", hub.port)).unwrap();
    let out = hub.cmd(None, &["start", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr(&out).trim_end(),
        format!("Port {} is used by another program.", hub.port)
    );
}

#[test]
fn start_fails_when_the_copy_cannot_be_made() {
    let hub = Hub::new();
    std::fs::write(hub.data_dir.join("runtime"), b"").unwrap();
    let out = hub.cmd(None, &["start", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("Could not prepare"), "{err}");
    let log = hub.data_dir.join("logs").join("hub.log");
    assert!(err.contains(&log.display().to_string()), "{err}");
    assert_eq!(hub.probe(), Probe::Stopped);
}

#[test]
fn package_files_can_be_replaced_while_the_core_runs() {
    let hub = Hub::new();
    let pkg = hub.root().join("pkg");
    let cli = hub.install_copy(&pkg);
    let out = start(&hub, Some(&cli), &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    for name in [file_name(CLI), file_name(BACKGROUND)] {
        std::fs::remove_file(pkg.join(name)).unwrap();
    }
    hub.install_copy(&pkg);
    assert!(matches!(hub.probe(), Probe::Running(_)));
}

#[test]
fn start_removes_unused_old_copies() {
    let hub = Hub::new();
    let old = hub.data_dir.join("runtime").join("0.1.0");
    std::fs::create_dir_all(&old).unwrap();
    let out = start(&hub, None, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!old.exists());
    assert!(hub.data_dir.join("runtime").join("0.2.0").is_dir());
}

#[test]
fn start_reports_a_core_that_cannot_be_launched() {
    let hub = Hub::new();
    let dir = hub.data_dir.join("runtime").join("0.2.0");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(background_name()), b"").unwrap();
    let out = hub.cmd(None, &["start", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    let log = hub.data_dir.join("logs").join("hub.log");
    assert_eq!(
        stderr(&out).lines().last().unwrap(),
        format!(
            "The core did not start on port {}. See {}",
            hub.port,
            log.display()
        )
    );
    let text = hub.log();
    assert!(
        text.contains("could not start") || text.contains("exited before answering"),
        "{text}"
    );
}

#[test]
fn status_drops_a_record_of_a_removed_desktop_app() {
    let hub = Hub::new();
    write_desktop_json(
        &hub.data_dir,
        &hub.root().join("gone").join("Alweice Hub.exe"),
    );
    let out = hub.cmd(None, &["status", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stderr(&out).contains("is gone; using this npm copy"));
    assert!(stdout(&out).starts_with("Alweice Hub 0.2.0\n"));
    assert!(!hub.data_dir.join("desktop.json").exists());

    write_desktop_json(
        &hub.data_dir,
        &hub.root().join("gone").join("Alweice Hub.exe"),
    );
    let out = hub.cmd(None, &["status", "--json", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stderr(&out).contains("is gone; using this npm copy"));
    let text = stdout(&out);
    assert_eq!(text.trim_end().lines().count(), 1, "{text}");
    serde_json::from_str::<serde_json::Value>(text.trim()).unwrap();
}

#[test]
fn status_ignores_a_broken_desktop_record() {
    let hub = Hub::new();
    let record = hub.data_dir.join("desktop.json");
    std::fs::write(&record, "{broken").unwrap();
    let out = hub.cmd(None, &["status", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).starts_with("Alweice Hub 0.2.0\n"));
    assert!(record.exists());
}

#[cfg(feature = "test-hooks")]
#[test]
fn status_points_out_an_older_running_copy() {
    let hub = Hub::new();
    let out = start(&hub, None, &[("HUB_TEST_VERSION", "0.1.9")]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(hub.data_dir.join("runtime").join("0.1.9").is_dir());
    let text = stdout(&hub.cmd(None, &["status", "--port", &hub.port_str()]));
    assert!(
        text.contains("           Running 0.1.9; run alweice-hub restart to use 0.2.0"),
        "{text}"
    );
    assert_eq!(hub.status_json()["runningVersion"], "0.1.9");
}
