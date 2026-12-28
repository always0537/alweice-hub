//! What the tests of this crate and of those that use it share.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use hub_base::store::Migration;

use crate::probe::CLEARED_VARS;

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

/// A link at `at` to `target`. Where this Windows user may not make one, a folder gets a
/// junction, which needs no right; for a file it is `false`, and says so.
pub fn link(target: &Path, at: &Path) -> bool {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::Unsupported && target.is_dir() => {
            let made = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .args([at, target].map(|path| path.to_string_lossy().replace('/', "\\")))
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
            true
        }
        Err(e) if e.kind() == ErrorKind::Unsupported => {
            eprintln!("skipped: cannot make links here: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

/// The machine's git (CI has one).
pub fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

/// Runs git with `args` (no repo settings of the machine's needed) and returns its first line
/// of output; fails the test when git fails.
pub fn sh(args: &[&str]) -> String {
    let mut cmd = std::process::Command::new(git());
    cmd.args(args);
    for var in CLEARED_VARS {
        cmd.env_remove(var);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// `git init -b main <dir>`.
pub fn init(dir: &Path) {
    sh(&["init", "-q", "-b", "main", s(dir)]);
}

/// An empty commit in `dir`.
pub fn commit(dir: &Path) {
    sh(&[
        "-C",
        s(dir),
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "--no-verify",
        "--allow-empty",
        "-m",
        "init",
    ]);
}

/// A repo with one commit at `dir`.
pub fn repo(dir: &Path) {
    init(dir);
    commit(dir);
}

/// `git -C <main> worktree add <path> -b <branch>`.
pub fn worktree(main: &Path, path: &Path, branch: &str) {
    sh(&[
        "-C",
        s(main),
        "worktree",
        "add",
        "-q",
        s(path),
        "-b",
        branch,
    ]);
}
