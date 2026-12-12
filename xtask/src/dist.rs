//! `cargo xtask dist [--debug]`: builds the web app and the executable, and puts the web app in
//! `alweice-web/` next to the executable, where the core looks for it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::ci::{cargo_command, npm, status_ok};
use crate::repo_root;

pub const WEB_DIR_NAME: &str = "alweice-web";

/// Where cargo puts its output: `CARGO_TARGET_DIR` when set (relative to the repo root), else
/// `<repo>/target`.
pub fn target_dir() -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => repo_root().join(dir),
        None => repo_root().join("target"),
    }
}

/// `<target>/debug` or `<target>/release`.
pub fn profile_dir(debug: bool) -> PathBuf {
    target_dir().join(if debug { "debug" } else { "release" })
}

pub fn exe_path(debug: bool) -> PathBuf {
    profile_dir(debug).join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX))
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// The `cargo build` arguments of `run`; `cargo xtask warm` builds with the same ones.
pub(crate) fn build_args(debug: bool, test_hooks: bool) -> Vec<&'static str> {
    let mut args = vec!["build", "-p", "hub-cli"];
    if !debug {
        args.push("--release");
    }
    if test_hooks {
        args.extend(["--features", "test-hooks"]);
    }
    args
}

/// `test_hooks` builds with the `test-hooks` feature (for `cargo xtask e2e`); `dist` itself never
/// does.
pub fn run(debug: bool, test_hooks: bool) -> bool {
    let root = repo_root();
    let web = root.join("web");
    println!("==> web: npm ci, npm run build");
    if !npm(&web, &["ci"]) || !npm(&web, &["run", "build"]) {
        return false;
    }
    println!("==> cargo build");
    if !status_ok(
        cargo_command()
            .args(build_args(debug, test_hooks))
            .current_dir(&root),
    ) {
        return false;
    }
    let out = profile_dir(debug).join(WEB_DIR_NAME);
    if out.exists()
        && let Err(e) = fs::remove_dir_all(&out)
    {
        eprintln!("cannot remove {}: {e}", out.display());
        return false;
    }
    if let Err(e) = copy_dir(&web.join("dist"), &out) {
        eprintln!("cannot copy the web app to {}: {e}", out.display());
        return false;
    }
    println!("dist: {} and {}", exe_path(debug).display(), out.display());
    true
}
