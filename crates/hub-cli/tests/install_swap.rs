//! `install` over an install, as processes, in the environment of `tests/install.rs`
//! (`common::install_env`): what moves with the executable, refusing an older version, and
//! `hub.db` backed up before a swap and put back when the swap fails or was interrupted.
//!
//! Every test here installs, which registers login start and changes PATH (Windows registry,
//! Linux systemd), so they are `#[ignore]` and do nothing unless `HUB_TEST_REAL_OS=1`:
//!
//! ```text
//! HUB_TEST_REAL_OS=1 cargo test -p hub-cli --features test-hooks --test install_swap -- --ignored
//! ```

#![cfg(feature = "test-hooks")]

mod common;

use common::install_env::{Env, db_backups, real_os};
use common::{free_port, text};

/// Every test sidecar of the installed executable moves with it: a swap to a version without
/// one leaves neither the file nor its `*.old`.
#[test]
#[ignore]
fn every_test_sidecar_moves_with_the_executable() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.install(
        &e.downloaded_with("0.0.1", &["test-check-delay"]),
        &["--port", &port.to_string()],
    );
    let delay = common::sidecar(&e.exe(), "test-check-delay");
    assert!(delay.is_file());

    e.install(&e.downloaded("0.0.2", false), &[]);
    assert_eq!(e.installed_version(), "0.0.2");
    assert!(!delay.exists());
    assert!(e.olds().is_empty(), "{:?}", e.olds());
}

/// An older version over a newer one, while it runs: refused, nothing changed.
#[test]
#[ignore]
fn an_older_version_is_refused() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.install(
        &e.downloaded("0.0.2", false),
        &["--port", &port.to_string()],
    );
    let pid = e.status()["pid"].clone();

    let out = e.run(&e.downloaded("0.0.1", false), &["install"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        "Alweice Hub 0.0.2 is installed, which is newer than 0.0.1. To install an older \
         version, run alweice-hub uninstall --purge first."
    );
    assert_eq!(e.installed_version(), "0.0.2");
    assert_eq!(e.status()["pid"], pid);
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert!(db_backups(&e.data()).is_empty());
}
