//! `cargo xtask warm`: builds, without running any check or test, what `cargo xtask ci` and
//! `cargo xtask e2e` compile, so that CI's `cache` job can save the Rust cache. Every step uses
//! the same arguments as `ci` and `dist`; stops at the first failure.

use crate::ci::{
    RELEASE_CLIPPY, RELEASE_TEST, cargo_command, clippy_args, status_ok, workspace_test_args,
};
use crate::{dist, repo_root};

/// The steps, in order: (name, cargo arguments).
pub(crate) fn steps() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("cargo clippy", clippy_args()),
        ("cargo clippy (release build)", RELEASE_CLIPPY.to_vec()),
        (
            "cargo test --no-run",
            [&["test", "--no-run"][..], &workspace_test_args()].concat(),
        ),
        (
            "cargo test --no-run (release build)",
            [&["test", "--no-run"][..], RELEASE_TEST].concat(),
        ),
        // What `cargo xtask e2e` builds (`dist --debug` with test hooks), without the web app.
        ("cargo build (e2e)", dist::build_args(true, true)),
    ]
}

pub fn run() -> bool {
    let root = repo_root();
    for (name, args) in steps() {
        println!("==> {name}");
        if !status_ok(cargo_command().args(&args).current_dir(&root)) {
            eprintln!("xtask warm: {name} failed");
            return false;
        }
    }
    println!("xtask warm: done");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ci::TEST_FEATURES;

    #[test]
    fn dist_build_args_for_e2e() {
        assert_eq!(
            dist::build_args(true, true),
            ["build", "-p", "hub-cli", "--features", "test-hooks"]
        );
        assert_eq!(
            dist::build_args(false, false),
            ["build", "-p", "hub-cli", "--release"]
        );
    }

    #[test]
    fn warm_uses_the_ci_and_dist_args() {
        let expected: Vec<(&str, Vec<&str>)> = vec![
            ("cargo clippy", clippy_args()),
            ("cargo clippy (release build)", RELEASE_CLIPPY.to_vec()),
            (
                "cargo test --no-run",
                [&["test", "--no-run", "--workspace"][..], TEST_FEATURES].concat(),
            ),
            (
                "cargo test --no-run (release build)",
                [&["test", "--no-run"][..], RELEASE_TEST].concat(),
            ),
            ("cargo build (e2e)", dist::build_args(true, true)),
        ];
        assert_eq!(steps(), expected);
    }
}
