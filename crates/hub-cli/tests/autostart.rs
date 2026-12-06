//! `autostart on|off` against the real login-item mechanism, under a test name. Machines without
//! one (most Linux CI runners) skip; the CI job `autostart-linux` covers systemd.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Hub, stderr, stdout};

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `false` (after saying so) when this machine has no login-item mechanism.
fn mechanism_available(hub: &Hub) -> bool {
    if hub.status_json()["autostart"].is_null() {
        eprintln!("skip: no login-item mechanism on this machine (autostart is null)");
        return false;
    }
    true
}

fn launcher(hub: &Hub) -> Vec<String> {
    hub.status_json()["launcher"]
        .as_array()
        .expect("no launcher")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

/// What `start` and the login item run from the copy (`alweice-hub` on Linux).
fn background_name() -> &'static str {
    hub_platform::Platform::native().paths.background_exe_name()
}

#[test]
fn autostart_on_off_and_a_simulated_login() {
    let hub = Hub::new();
    if !mechanism_available(&hub) {
        return;
    }
    let port = hub.port_str();
    let out = hub.cmd(None, &["autostart", "on", "--port", &port]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("Starts at login ("));

    let v = hub.status_json();
    assert_eq!(v["autostart"], true);
    assert_eq!(v["state"], "stopped");
    let argv = launcher(&hub);
    let copy = hub
        .data_dir
        .join("runtime")
        .join("0.2.0")
        .join(background_name());
    assert_eq!(canon(Path::new(&argv[0])), canon(&copy));
    assert_eq!(argv[1..], ["run", "--port", port.as_str()]);

    // What the login item would run, with this test's environment so it never sees the real
    // data folder.
    let rest: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    let mut child = hub.spawn(Some(Path::new(&argv[0])), &rest, &[]);
    let began = Instant::now();
    while hub.status_json()["state"] != "running" {
        assert!(began.elapsed() < Duration::from_secs(30), "no core");
        std::thread::sleep(Duration::from_millis(300));
    }
    let v = hub.status_json();
    assert_eq!(
        canon(Path::new(v["runningExecPath"].as_str().unwrap())),
        canon(Path::new(&argv[0]))
    );
    assert_eq!(v["autostart"], true);

    let out = hub.cmd(None, &["autostart", "off", "--port", &port]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).trim_end(), "No longer starts at login.");
    let v = hub.status_json();
    assert_eq!(v["autostart"], false);
    assert_eq!(v["state"], "running");

    let out = hub.cmd(None, &["autostart", "off", "--port", &port]);
    assert_eq!(stdout(&out).trim_end(), "Not registered.");
    let out = hub.cmd(None, &["stop", "--port", &port]);
    assert_eq!(out.status.code(), Some(0));
    let _ = child.wait();
}

#[cfg(feature = "test-hooks")]
#[test]
fn restart_after_an_upgrade_repoints_the_login_item() {
    let hub = Hub::new();
    if !mechanism_available(&hub) {
        return;
    }
    let port = hub.port_str();
    let old = [("HUB_TEST_VERSION", "0.1.9")];
    let out = hub.cmd_env(None, &["autostart", "on", "--port", &port], &old);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let out = hub.cmd_env(None, &["start", "--port", &port], &old);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    hub.track(hub.status_json()["pid"].as_u64().unwrap() as u32);
    let old_dir = hub.data_dir.join("runtime").join("0.1.9");
    assert!(canon(Path::new(&launcher(&hub)[0])).starts_with(canon(&old_dir)));

    let out = hub.cmd(None, &["restart", "--port", &port]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let v = hub.status_json();
    hub.track(v["pid"].as_u64().unwrap() as u32);
    let argv = launcher(&hub);
    let new_dir = hub.data_dir.join("runtime").join("0.2.0");
    assert!(
        canon(Path::new(&argv[0])).starts_with(canon(&new_dir)),
        "{argv:?}"
    );
    assert_eq!(argv[argv.len() - 2..], ["--port", port.as_str()]);
    assert_eq!(v["runningVersion"], "0.2.0");
    assert!(!old_dir.exists());
}
