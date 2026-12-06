//! `_installer` through the built command. Only commands that leave the user's PATH alone run
//! here (`check-npm`, `stop`, `resume`, and the refusals); `post-install` and `uninstall` change
//! the user's real PATH, so they are only tested on the fake platform.

mod common;

use std::path::{Path, PathBuf};

use common::*;

/// `<root>/Alweice Hub/bin/<cli>` next to a stand-in `Alweice Hub.exe`; returns the command.
fn layout(hub: &Hub) -> PathBuf {
    let dir = hub.root().join("Alweice Hub");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(dir.join("Alweice Hub.exe"), b"stand-in").unwrap();
    let cli = bin.join(Path::new(CLI).file_name().unwrap());
    std::fs::copy(CLI, &cli).unwrap();
    cli
}

/// A folder holding what looks like the npm version's command on either system.
fn npm_folder(hub: &Hub) -> PathBuf {
    let dir = hub.root().join("npm bin");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("alweice-hub.cmd"), b"@echo off").unwrap();
    std::fs::write(dir.join("alweice-hub"), b"").unwrap();
    dir
}

fn path_of(dirs: &[&Path]) -> String {
    std::env::join_paths(dirs)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

#[test]
fn check_npm_reports_another_command_on_path() {
    let hub = Hub::new();
    let npm = npm_folder(&hub);
    let excluded = hub.root().join("Alweice Hub").join("bin");
    let path = path_of(&[&excluded, &npm]);
    let excluded = excluded.to_string_lossy().into_owned();
    let out = hub.cmd_env(
        None,
        &["_installer", "check-npm", "--exclude", &excluded],
        &[("PATH", &path)],
    );
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let found = PathBuf::from(stdout(&out).trim());
    assert_eq!(found.parent(), Some(npm.as_path()));

    let npm_str = npm.to_string_lossy().into_owned();
    let out = hub.cmd_env(
        None,
        &["_installer", "check-npm", "--exclude", &npm_str],
        &[("PATH", &path)],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_eq!(stdout(&out), "");
    assert!(!hub.data_dir.join("logs").join("hub.log").exists());
}

#[test]
fn check_npm_ignores_a_desktop_record_and_writes_nothing() {
    let hub = Hub::new();
    // An app that exists: npm commands would refuse to run.
    let app = hub.root().join("Alweice Hub.exe");
    std::fs::write(&app, b"stand-in").unwrap();
    write_desktop_json(&hub.data_dir, &app);
    let npm = npm_folder(&hub);
    let path = path_of(&[&npm]);
    let out = hub.cmd_env(
        None,
        &["_installer", "check-npm", "--exclude", "nowhere"],
        &[("PATH", &path)],
    );
    assert_eq!(out.status.code(), Some(3));
    assert!(
        !stderr(&out).contains("npm uninstall -g"),
        "{}",
        stderr(&out)
    );
    assert!(!hub.data_dir.join("logs").exists());
}

#[test]
fn installer_commands_refuse_outside_the_install() {
    let hub = Hub::new();
    for command in ["stop", "post-install", "resume", "uninstall"] {
        let out = hub.cmd(None, &["_installer", command]);
        assert_eq!(out.status.code(), Some(1), "{command}");
        assert_eq!(
            stderr(&out).trim(),
            format!("_installer {command} only runs from the desktop app's installation.")
        );
    }
    assert!(!hub.data_dir.join("logs").exists());
}

#[test]
fn installer_is_not_in_the_usage() {
    let hub = Hub::new();
    let out = hub.cmd(None, &["--help"]);
    assert!(!stdout(&out).contains("_installer"));
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["--help"]);
    assert!(!stdout(&out).contains("_installer"));
}

#[test]
fn stop_and_resume_in_the_install_when_not_running() {
    let hub = Hub::new();
    let cli = layout(&hub);
    let out = hub.cmd(Some(&cli), &["_installer", "stop"]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_eq!(stdout(&out).trim(), "Not running.");
    let out = hub.cmd(
        Some(&cli),
        &["_installer", "resume", "--port", &hub.port_str()],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let log = hub.log();
    for line in [
        " installer: stop\n",
        " installer: stop exit 0\n",
        &format!(" installer: resume --port {}\n", hub.port),
        " installer: resume exit 0\n",
    ] {
        assert!(log.contains(line), "{line:?} not in {log}");
    }
}

#[test]
fn installer_port_must_be_valid() {
    let hub = Hub::new();
    let cli = layout(&hub);
    for port in ["0", "70000", "abc"] {
        let out = hub.cmd(Some(&cli), &["_installer", "resume", "--port", port]);
        assert_eq!(out.status.code(), Some(1), "{port}");
    }
}
