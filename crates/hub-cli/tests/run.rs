//! `run`: the core in the foreground.

mod common;

use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use common::{BACKGROUND, CLI, Hub, first_line, post_stop, stderr, wait_exit, write_desktop_json};
use hub_core::{ForeignKind, Probe, files, time};
use hub_platform::Platform;

fn is_running(p: &Probe) -> bool {
    matches!(p, Probe::Running(_))
}

fn same_file(a: &str, b: &str) -> bool {
    let canon = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| Path::new(p).to_path_buf());
    canon(a) == canon(b)
}

fn run_and_stop(exe: &str) {
    let hub = Hub::new();
    let port = hub.port_str();
    let mut child = hub.spawn(Some(Path::new(exe)), &["run", "--port", &port], &[]);
    let info = match hub.wait_probe(Duration::from_secs(5), is_running) {
        Probe::Running(info) => info,
        other => panic!("not running: {other:?}"),
    };
    assert!(same_file(&info.exec_path, exe), "{}", info.exec_path);
    assert_eq!(info.pid, child.id());
    assert_eq!(
        first_line(&mut child),
        format!(
            "Alweice Hub 0.2.0 (pid {}): http://127.0.0.1:{port}",
            child.id()
        )
    );

    let record = files::read_core_file(&hub.data_dir).expect("core.json");
    assert_eq!(record.pid, child.id());
    assert_eq!(record.port, hub.port);
    let recorded = time::parse_time(&record.started_at).unwrap();
    let actual = Platform::native().processes.start_time(child.id()).unwrap();
    let diff = recorded
        .duration_since(actual)
        .unwrap_or_else(|e| e.duration());
    assert!(diff <= Duration::from_secs(10), "{diff:?}");

    assert_eq!(post_stop(hub.port), Some(202));
    let status = wait_exit(&mut child, Duration::from_secs(5)).expect("run did not exit");
    assert_eq!(status.code(), Some(0));
    assert!(files::read_core_file(&hub.data_dir).is_none());
    let log = hub.log();
    assert!(log.contains("core: listening on"), "{log}");
    assert!(log.contains("core: stopped"), "{log}");
}

#[test]
fn run_serves_until_stopped() {
    run_and_stop(CLI);
}

#[test]
fn background_entry_runs_too() {
    run_and_stop(BACKGROUND);
}

#[test]
fn run_on_a_taken_port_fails() {
    let hub = Hub::new();
    // Bound but not listening: connections are refused, so the probe passes and the bind fails.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _taken = rt.block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket
            .bind(std::net::SocketAddr::from(([127, 0, 0, 1], hub.port)))
            .unwrap();
        socket
    });
    let out = hub.cmd(None, &["run", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains(&format!("Port {} is used by another program.", hub.port)),
        "{}",
        stderr(&out)
    );
    assert!(
        hub.log()
            .contains(&format!("cannot listen on port {}", hub.port)),
        "{}",
        hub.log()
    );
}

#[test]
fn run_checks_the_port_before_binding() {
    let hub = Hub::new();
    let _taken = TcpListener::bind(("127.0.0.1", hub.port)).unwrap();
    let out = hub.cmd(None, &["run", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        hub.log()
            .contains("already answers on 127.0.0.1; not listening"),
        "{}",
        hub.log()
    );
}

#[test]
fn run_refuses_quietly_when_the_desktop_app_is_there() {
    let hub = Hub::new();
    let app = hub.root().join("Alweice Hub.exe");
    std::fs::write(&app, b"").unwrap();
    write_desktop_json(&hub.data_dir, &app);
    let out = hub.cmd(None, &["run", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!stderr(&out).contains("npm uninstall"), "{}", stderr(&out));
    assert!(TcpListener::bind(("127.0.0.1", hub.port)).is_ok());
    assert!(
        hub.log().contains("cli: desktop app present; not starting"),
        "{}",
        hub.log()
    );
}

#[cfg(feature = "test-hooks")]
mod hooks {
    use super::*;

    #[test]
    fn panic_hook_ends_run_with_1() {
        let hub = Hub::new();
        let trigger = hub.root().join("panic");
        std::fs::write(&trigger, b"").unwrap();
        let mut child = hub.spawn(
            None,
            &["run", "--port", &hub.port_str()],
            &[("HUB_TEST_PANIC_FILE", trigger.to_str().unwrap())],
        );
        let status = wait_exit(&mut child, Duration::from_secs(5)).expect("run did not exit");
        assert_eq!(status.code(), Some(1));
        assert!(!trigger.exists());
        assert!(
            hub.log().contains("server task ended unexpectedly"),
            "{}",
            hub.log()
        );
        assert!(files::read_core_file(&hub.data_dir).is_none());
    }

    #[test]
    fn hang_hook_follows_the_file() {
        let hub = Hub::new();
        let hang = hub.root().join("hang");
        let mut child = hub.spawn(
            None,
            &["run", "--port", &hub.port_str()],
            &[("HUB_TEST_HANG_FILE", hang.to_str().unwrap())],
        );
        assert!(is_running(
            &hub.wait_probe(Duration::from_secs(5), is_running)
        ));
        std::fs::write(&hang, b"").unwrap();
        assert_eq!(hub.probe(), Probe::Foreign(ForeignKind::Timeout));
        std::fs::remove_file(&hang).unwrap();
        assert!(is_running(&hub.probe()));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn version_hook_changes_the_reported_version() {
        let hub = Hub::new();
        let mut child = hub.spawn(
            None,
            &["run", "--port", &hub.port_str()],
            &[("HUB_TEST_VERSION", "0.1.9")],
        );
        let probe = hub.wait_probe(Duration::from_secs(5), is_running);
        let _ = child.kill();
        let _ = child.wait();
        match probe {
            Probe::Running(info) => assert_eq!(info.version, "0.1.9"),
            other => panic!("{other:?}"),
        }
    }
}
