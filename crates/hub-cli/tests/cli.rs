//! Arguments, usage, `version`, the desktop-app refusal, and the helper's own guards.

mod common;

use std::path::Path;

use common::{BACKGROUND, Hub, stderr, stdout, write_desktop_json};
use hub_core::Probe;

#[test]
fn version_prints_version() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "0.2.0\n");
}

#[test]
fn background_entry_prints_version() {
    let hub = Hub::new();
    let out = hub.cmd(Some(Path::new(BACKGROUND)), &["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "0.2.0\n");
}

#[test]
fn help_prints_usage() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).lines().next(), Some("Alweice Hub 0.2.0"));
    let out = hub.cmd(None, &[]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("Usage: alweice-hub <command> [--port <n>]"));
}

#[test]
fn unknown_command_fails_with_usage() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["nope"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.starts_with("Unknown command nope\n\nAlweice Hub 0.2.0"),
        "{err}"
    );
    assert!(err.contains("Usage: alweice-hub"), "{err}");
}

#[test]
fn bad_port_fails() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["start", "--port", "70000"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).starts_with("--port needs a number from 1 to 65535\n"));
}

fn assert_refused(out: &std::process::Output) {
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(out);
    assert!(
        err.contains("npm uninstall -g @alweice0537/alweice-hub"),
        "{err}"
    );
    assert!(err.contains("uninstall the desktop app first"), "{err}");
}

#[test]
fn desktop_app_present_refuses_everything() {
    let hub = Hub::new();
    let app = hub.root().join("Alweice Hub.exe");
    std::fs::write(&app, b"").unwrap();
    write_desktop_json(&hub.data_dir, &app);
    let port = hub.port_str();
    for args in [
        &["status", "--port", &port][..],
        &["start", "--port", &port],
        &["stop", "--port", &port],
        &["autostart", "on", "--port", &port],
        &["version"],
        &["--help"],
        &["nope"],
    ] {
        let out = hub.cmd(None, args);
        assert_refused(&out);
        assert!(stdout(&out).is_empty(), "{args:?}");
    }
    assert_eq!(hub.probe(), Probe::Stopped);
    assert!(hub.data_dir.join("desktop.json").exists());
}

#[test]
fn desktop_app_gone_removes_the_record() {
    let hub = Hub::new();
    write_desktop_json(
        &hub.data_dir,
        &hub.root().join("missing").join("Alweice Hub.exe"),
    );
    let out = hub.cmd(None, &["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "0.2.0\n");
    assert!(
        stderr(&out).contains("is gone; using this npm copy"),
        "{}",
        stderr(&out)
    );
    assert!(!hub.data_dir.join("desktop.json").exists());
}

#[test]
fn unreadable_desktop_record_is_ignored_and_kept() {
    let hub = Hub::new();
    let record = hub.data_dir.join("desktop.json");
    for text in ["{broken", r#"{"pid": 1}"#] {
        std::fs::write(&record, text).unwrap();
        let out = hub.cmd(None, &["version"]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(stdout(&out), "0.2.0\n");
        assert!(stderr(&out).is_empty(), "{}", stderr(&out));
        assert!(record.exists());
    }
}

#[test]
#[should_panic(expected = "pass --port")]
fn helper_refuses_a_command_without_port() {
    let hub = Hub::new();
    hub.cmd(None, &["status"]);
}

#[test]
#[should_panic(expected = "must not override HUB_DATA_DIR")]
fn helper_refuses_to_override_the_data_dir() {
    let hub = Hub::new();
    hub.cmd_env(None, &["version"], &[("HUB_DATA_DIR", "elsewhere")]);
}

fn desktop_app_installed(hub: &Hub) {
    let app = hub.root().join("Alweice Hub.exe");
    std::fs::write(&app, b"").unwrap();
    write_desktop_json(&hub.data_dir, &app);
}

#[test]
fn the_npm_package_copy_refuses() {
    let hub = Hub::new();
    desktop_app_installed(&hub);
    let cli = hub.install_copy(&hub.root().join("pkg"));
    let out = hub.cmd(Some(&cli), &["start", "--port", &hub.port_str()]);
    assert_refused(&out);
    assert_eq!(hub.probe(), Probe::Stopped);
}

#[test]
fn the_runtime_copy_refuses() {
    let hub = Hub::new();
    desktop_app_installed(&hub);
    let dir = hub.data_dir.join("runtime").join("0.2.0");
    let cli = hub.install_copy(&dir);
    let out = hub.cmd(Some(&cli), &["status", "--port", &hub.port_str()]);
    assert_refused(&out);

    // What the login item runs.
    let background = dir.join(Path::new(BACKGROUND).file_name().unwrap());
    let out = hub.cmd(Some(&background), &["run", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(std::net::TcpListener::bind(("127.0.0.1", hub.port)).is_ok());
    assert!(
        hub.log().contains("desktop app present; not starting"),
        "{}",
        hub.log()
    );
}
