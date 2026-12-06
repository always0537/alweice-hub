//! The desktop app's `alweice-hub`, laid out as `<folder>/bin/alweice-hub(.exe)` next to a stand-in
//! `Alweice Hub.exe` (any file). Linux has no desktop app, but the same layout puts the command
//! in desktop mode there too, so these tests cover that path on both platforms. No app runs:
//! the real app is covered by the desktop crate's lifecycle tests.

mod common;

use std::path::PathBuf;

use common::*;

const LOGIN_FIRST: &str = "Alweice Hub runs as a desktop app. Log in to the desktop first.";
const AUTOSTART: &str = "Start at login is managed by the installer for the desktop app.";

/// `<root>/Alweice Hub/bin/<cli>` next to a stand-in `Alweice Hub.exe`; returns the command.
fn layout(hub: &Hub) -> PathBuf {
    let dir = hub.root().join("Alweice Hub");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(dir.join("Alweice Hub.exe"), b"stand-in").unwrap();
    let name = std::path::Path::new(CLI).file_name().unwrap();
    let cli = bin.join(name);
    std::fs::copy(CLI, &cli).unwrap();
    cli
}

fn no_npm_refusal(out: &std::process::Output) {
    let all = format!("{}{}", stdout(out), stderr(out));
    assert!(!all.contains("npm uninstall -g"), "{all}");
}

#[test]
fn version_prints_the_version() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).trim(), "0.2.0");
    no_npm_refusal(&out);
}

#[test]
fn autostart_is_the_installers() {
    let hub = Hub::new();
    let cli = layout(&hub);
    for value in ["on", "off"] {
        let out = hub.cmd(Some(&cli), &["autostart", value, "--port", &hub.port_str()]);
        assert_eq!(out.status.code(), Some(1), "{value}");
        assert_eq!(stderr(&out).trim(), AUTOSTART, "{value}");
        no_npm_refusal(&out);
    }
}

#[test]
fn start_without_a_desktop_asks_to_log_in() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd_env(
        Some(&cli),
        &["start", "--port", &hub.port_str()],
        &[("SSH_CONNECTION", "1")],
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr(&out).lines().next(),
        Some(LOGIN_FIRST),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("Log: "));
    assert!(!hub_core::files::desktop_file_path(&hub.data_dir).exists());
    no_npm_refusal(&out);
}

#[test]
fn status_json_without_the_app() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["status", "--json", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    let value: serde_json::Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    assert_eq!(value["desktop"], serde_json::json!({"running": false}));
    assert_eq!(value["manager"], "desktop");
    assert_eq!(value["port"], hub.port);
    assert!(value["linger"].is_null());
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort();
    let mut want = vec![
        "version",
        "api",
        "port",
        "state",
        "manager",
        "autostart",
        "linger",
        "launcher",
        "dataDir",
        "log",
        "desktop",
    ];
    want.sort();
    assert_eq!(keys, want);
    no_npm_refusal(&out);
}

#[test]
fn status_text_without_the_app() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["status", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Alweice Hub 0.2.0 (desktop app)");
    assert_eq!(lines[1], "App:       not running");
    assert_eq!(lines[2], "Core:      no");
    assert!(lines[3].starts_with("At login:  "), "{text}");
    assert!(lines[4].starts_with("Data:      "), "{text}");
    assert!(lines[5].starts_with("Log:       "), "{text}");
}

#[test]
fn stop_without_the_app_is_not_running() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["stop", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).trim(), "Not running.");
}

#[test]
fn update_check_is_refused() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["_update-check"]);
    assert_eq!(out.status.code(), Some(1));
    no_npm_refusal(&out);
}

#[test]
fn help_is_the_desktop_usage() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("stop              Quit Alweice Hub"));
    assert!(!stdout(&out).contains("autostart"));
}

#[test]
fn a_recorded_app_does_not_trigger_the_npm_refusal() {
    let hub = Hub::new();
    let cli = layout(&hub);
    write_desktop_json(
        &hub.data_dir,
        &hub.root().join("Alweice Hub").join("Alweice Hub.exe"),
    );
    let out = hub.cmd(Some(&cli), &["status", "--port", &hub.port_str()]);
    assert_eq!(out.status.code(), Some(0));
    no_npm_refusal(&out);
}
