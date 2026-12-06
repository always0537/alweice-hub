//! `desktop-lifecycle`: builds the desktop app with the test switches, lays it out like an
//! install folder and runs `desktop/src-tauri/tests/lifecycle.rs` against it, one test at a time.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::ci::{cargo_program, count_cargo_passed, npm_ci};
use crate::repo_root;

/// Merged into tauri.conf.json at build time, so the test build's single-instance lock never
/// meets an installed app's.
const TAURI_CONFIG: &str = r#"{"identifier":"com.alweice.hub.test"}"#;
const FEATURES: &str = "test-hooks,tauri/custom-protocol";

fn cargo(root: &Path, target_dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(cargo_program());
    cmd.current_dir(root)
        .env("TAURI_CONFIG", TAURI_CONFIG)
        .args(args)
        .arg("--target-dir")
        .arg(target_dir);
    cmd
}

fn ok(cmd: &mut Command) -> bool {
    match cmd.status() {
        Ok(s) => s.success(),
        Err(e) => {
            eprintln!("cannot run {:?}: {e}", cmd.get_program());
            false
        }
    }
}

fn copy(from: &Path, to: &Path) -> bool {
    if let Some(dir) = to.parent()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        eprintln!("cannot create {}: {e}", dir.display());
        return false;
    }
    match std::fs::copy(from, to) {
        Ok(_) => true,
        Err(e) => {
            eprintln!("cannot copy {} to {}: {e}", from.display(), to.display());
            false
        }
    }
}

/// `build_ui`: false when `xtask ci` has just built `desktop/ui`.
pub fn run(filter: Option<&str>, build_ui: bool) -> bool {
    if !cfg!(windows) {
        println!("desktop-lifecycle: the desktop app is Windows only; skipped");
        return true;
    }
    let root = repo_root();
    if build_ui && !npm_ci(&root.join("desktop").join("ui")) {
        return false;
    }
    // Its own target folder: TAURI_CONFIG differs from the other builds, which would otherwise
    // rebuild each other's artifacts back and forth.
    let target_dir = root.join("target").join("lifecycle-build");
    if !ok(&mut cargo(
        &root,
        &target_dir,
        &["build", "-p", "hub-cli", "--features", "test-hooks"],
    )) {
        return false;
    }
    if !ok(&mut cargo(
        &root,
        &target_dir,
        &["build", "-p", "hub-desktop", "--features", FEATURES],
    )) {
        return false;
    }
    let built = target_dir.join("debug");
    let app_dir = root
        .join("target")
        .join("desktop-lifecycle")
        .join("Alweice Hub");
    if !copy(
        &built.join("hub-desktop.exe"),
        &app_dir.join("Alweice Hub.exe"),
    ) || !copy(
        &built.join("alweice-hub.exe"),
        &app_dir.join("bin").join("alweice-hub.exe"),
    ) {
        return false;
    }

    let mut cmd = cargo(
        &root,
        &target_dir,
        &[
            "test",
            "-p",
            "hub-desktop",
            "--features",
            FEATURES,
            "--test",
            "lifecycle",
        ],
    );
    cmd.args(["--", "--ignored", "--test-threads=1", "--show-output"])
        .env("HUB_TEST_APP_DIR", &app_dir)
        .stdout(Stdio::piped());
    if let Some(name) = filter {
        cmd.arg(name);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot run cargo test: {e}");
            return false;
        }
    };
    let mut captured = String::new();
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            println!("{line}");
            captured.push_str(&line);
            captured.push('\n');
        }
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return false;
    }
    let passed = count_cargo_passed(&captured);
    if passed == 0 {
        eprintln!("desktop-lifecycle ran 0 tests");
        return false;
    }
    println!("desktop-lifecycle: {passed} passed");
    true
}
