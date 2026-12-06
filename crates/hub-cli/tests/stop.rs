//! `stop` and `restart`, including the forced stop and the cases it must leave alone.

mod common;

use std::process::Child;
use std::time::{Duration, Instant, SystemTime};

use common::{Hub, stderr, stdout};
use hub_core::files::{self, CoreFile};
use hub_core::{Probe, time};
use hub_platform::Platform;

fn is_running(p: &Probe) -> bool {
    matches!(p, Probe::Running(_))
}

fn start(hub: &Hub, extra_env: &[(&str, &str)]) -> u32 {
    let out = hub.cmd_env(None, &["start", "--port", &hub.port_str()], extra_env);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let pid = hub.status_json()["pid"].as_u64().expect("no pid") as u32;
    hub.track(pid);
    pid
}

fn stop(hub: &Hub) -> std::process::Output {
    hub.cmd(None, &["stop", "--port", &hub.port_str()])
}

/// Another data folder's core on `hub`'s port.
fn foreign_core(hub: &Hub, other: &Hub) -> Child {
    let child = other.spawn(None, &["run", "--port", &hub.port_str()], &[]);
    let started = Instant::now();
    while !is_running(&other.probe_port(hub.port)) {
        assert!(started.elapsed() < Duration::from_secs(10), "no core");
        std::thread::sleep(Duration::from_millis(200));
    }
    child
}

fn end(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn stop_when_nothing_runs() {
    let hub = Hub::new();
    let out = stop(&hub);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).trim_end(), "Not running.");
}

#[test]
fn stop_asks_the_core_to_stop() {
    let hub = Hub::new();
    let pid = start(&hub, &[]);
    let began = Instant::now();
    let out = stop(&hub);
    let elapsed = began.elapsed();
    assert!(!Platform::native().processes.is_alive(pid));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim_end(), "Stopped.");
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

#[cfg(feature = "test-hooks")]
#[test]
fn stop_hung() {
    let hub = Hub::new();
    let hang = hub.root().join("hang");
    let pid = start(&hub, &[("HUB_TEST_HANG_FILE", hang.to_str().unwrap())]);
    std::fs::write(&hang, b"").unwrap();
    let began = Instant::now();
    let out = stop(&hub);
    let elapsed = began.elapsed();
    eprintln!("timing: stop_hung {} ms", elapsed.as_millis());
    assert!(!Platform::native().processes.is_alive(pid));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim_end(), "Stopped (forced).");
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
}

#[test]
fn another_users_core_is_left_alone() {
    let hub = Hub::new();
    let other = Hub::new();
    let core = foreign_core(&hub, &other);
    let out = stop(&hub);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stdout(&out).trim_end(),
        format!("Not running. Port {} is used by another program.", hub.port)
    );
    assert!(is_running(&other.probe_port(hub.port)));
    end(core);
}

#[test]
fn a_reused_pid_is_not_killed() {
    let hub = Hub::new();
    let other = Hub::new();
    let core = foreign_core(&hub, &other);
    let pid = core.id();
    let an_hour_ago = SystemTime::now() - Duration::from_secs(60 * 60);
    files::write_core_file(
        &hub.data_dir,
        &CoreFile {
            pid,
            port: hub.port,
            started_at: time::format_time(an_hour_ago),
        },
    )
    .unwrap();
    let out = stop(&hub);
    assert_eq!(out.status.code(), Some(0));
    assert!(Platform::native().processes.is_alive(pid));
    assert!(is_running(&other.probe_port(hub.port)));
    end(core);
}

#[test]
fn a_record_for_another_port_is_not_trusted() {
    let hub = Hub::new();
    let other = Hub::new();
    let core = foreign_core(&hub, &other);
    let pid = core.id();
    let started = Platform::native().processes.start_time(pid).unwrap();
    files::write_core_file(
        &hub.data_dir,
        &CoreFile {
            pid,
            port: hub.port.wrapping_add(1),
            started_at: time::format_time(started),
        },
    )
    .unwrap();
    let out = stop(&hub);
    assert_eq!(out.status.code(), Some(0));
    assert!(Platform::native().processes.is_alive(pid));
    end(core);
}

#[test]
fn restart_replaces_the_core() {
    let hub = Hub::new();
    let first = start(&hub, &[]);
    let out = hub.cmd(None, &["restart", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let second = hub.status_json()["pid"].as_u64().unwrap() as u32;
    hub.track(second);
    assert_ne!(first, second);
    assert!(is_running(&hub.probe()));
}

#[test]
fn restart_when_nothing_runs_starts_it() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["restart", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("Not running.\nRunning: "), "{text}");
    hub.track(hub.status_json()["pid"].as_u64().unwrap() as u32);
}
