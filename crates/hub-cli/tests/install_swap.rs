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

use std::fs;
use std::path::{Path, PathBuf};

use common::install_env::{Env, db_backups, real_os};
use common::{free_port, sidecar, text};

/// The bytes of `path`; `None` when it is missing.
fn bytes(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

/// Installs 0.0.1 on a free port; the core runs.
fn installed_0_0_1(e: &Env) -> PathBuf {
    let first = e.downloaded("0.0.1", false);
    e.install(&first, &["--port", &free_port().to_string()]);
    first
}

/// `stop` with the installed executable: the database files stay still from here on.
fn stop(e: &Env) {
    let out = e.run(&e.exe(), &["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

fn db(e: &Env) -> PathBuf {
    e.data().join("hub.db")
}

fn wal(e: &Env) -> PathBuf {
    e.data().join("hub.db-wal")
}

/// `hub.db`, `hub.db-wal` and `hub.db-shm`.
fn db_files(e: &Env) -> [PathBuf; 3] {
    [db(e), wal(e), e.data().join("hub.db-shm")]
}

/// As if the run that installed 0.0.2 died after copying the executable: the old set is
/// `*.old`, the new executable is in place, `VERSION` still says 0.0.1.
fn interrupt_a_swap(e: &Env) {
    let exe = e.exe();
    let old = |p: &Path| PathBuf::from(format!("{}.old", p.display()));
    fs::rename(&exe, old(&exe)).unwrap();
    let version_file = sidecar(&exe, "test-version");
    fs::rename(&version_file, old(&version_file)).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_alweice-hub"), &exe).unwrap();
    fs::write(&version_file, "0.0.2").unwrap();
}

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

/// A new version that upgrades the database and then fails: the database is put back byte for
/// byte, with the old set.
#[test]
#[ignore]
fn a_database_the_new_version_upgraded_is_put_back() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    stop(&e);
    let (db_before, wal_before) = (bytes(&db(&e)), bytes(&wal(&e)));
    assert!(db_before.is_some());

    let out = e.run(&e.downloaded_with("0.0.2", &["test-bump-db"]), &["install"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.starts_with("Install failed at start: "), "{stderr}");
    assert!(stderr.contains("Kept 0.0.1."), "{stderr}");
    assert_eq!(bytes(&db(&e)), db_before);
    assert_eq!(bytes(&wal(&e)), wal_before);
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
    assert_eq!(e.installed_version(), "0.0.1");
    assert!(!sidecar(&e.exe(), "test-bump-db").exists());
    assert!(e.olds().is_empty(), "{:?}", e.olds());
}

/// The same while the old core runs: it runs again, on its own database (it could not open the
/// upgraded one).
#[test]
#[ignore]
fn the_old_core_runs_again_on_its_own_database() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);

    let out = e.run(&e.downloaded_with("0.0.2", &["test-bump-db"]), &["install"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("Kept 0.0.1."), "{stderr}");
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

/// The old core that is started again after a failed swap does not start either (it has a
/// `.test-fail-serve` of its own, which the running core never read): no `Kept`, and a second
/// line that asks for the install command to be run again.
#[test]
#[ignore]
fn a_rollback_that_cannot_start_the_old_core_says_so() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    fs::write(sidecar(&e.exe(), "test-fail-serve"), "").unwrap();

    let out = e.run(&e.downloaded("0.0.2", true), &["install"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    let log = e.data().join("logs").join("core.log");
    assert!(
        lines[0].starts_with("Install failed at start: "),
        "{stderr}"
    );
    assert!(
        lines[0].ends_with(&format!(". Log: {}", log.display())),
        "{stderr}"
    );
    assert!(!lines[0].contains("Kept"), "{stderr}");
    assert_eq!(
        lines[1],
        "Could not go back to 0.0.1; run the install command again to repair."
    );
}

/// A backup that fails halfway (`hub.db-wal` is a folder, so it cannot be copied): no backup
/// is left, nothing was swapped, the database is as it was.
#[test]
#[ignore]
fn a_backup_that_fails_changes_nothing() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    stop(&e);
    let _ = fs::remove_file(wal(&e));
    fs::create_dir(wal(&e)).unwrap();
    let db_before = bytes(&db(&e));
    assert!(db_before.is_some());

    let out = e.run(&e.downloaded("0.0.2", false), &["install"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.starts_with(&format!(
            "Install failed at backup: {}: ",
            wal(&e).display()
        )),
        "{stderr}"
    );
    assert!(stderr.contains("Kept 0.0.1."), "{stderr}");
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
    assert_eq!(e.installed_version(), "0.0.1");
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert_eq!(bytes(&db(&e)), db_before);
    fs::remove_dir(wal(&e)).unwrap();
}

/// No database before the swap: the one the failing new version made is deleted.
#[test]
#[ignore]
fn a_database_the_new_version_made_is_removed() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    stop(&e);
    for file in db_files(&e) {
        let _ = fs::remove_file(file);
    }

    let out = e.run(&e.downloaded_with("0.0.2", &["test-bump-db"]), &["install"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    for file in db_files(&e) {
        assert!(!file.exists(), "{}", file.display());
    }
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

/// A swap without a database before it succeeds: the marker goes too.
#[test]
#[ignore]
fn a_swap_without_a_database_leaves_no_marker() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    stop(&e);
    for file in db_files(&e) {
        let _ = fs::remove_file(file);
    }

    e.install(&e.downloaded("0.0.2", false), &[]);
    assert_eq!(e.status()["runningVersion"], "0.0.2");
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

/// An interrupted swap with a backup: the database comes back from it with the old set.
#[test]
#[ignore]
fn an_unfinished_swap_puts_the_database_back() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let first = installed_0_0_1(&e);
    stop(&e);
    let db_before = bytes(&db(&e)).unwrap();
    fs::copy(db(&e), e.data().join("hub.db.bak")).unwrap();
    fs::write(db(&e), "upgraded by 0.0.2").unwrap();
    interrupt_a_swap(&e);

    e.install(&first, &[]);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    stop(&e);
    assert_eq!(bytes(&db(&e)), Some(db_before));
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

/// An interrupted swap with the "no database" marker: the database the new version made goes
/// (the old core could not open it), and the old core makes a new one.
#[test]
#[ignore]
fn an_unfinished_swap_with_the_none_marker_drops_the_database() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let first = installed_0_0_1(&e);
    stop(&e);
    fs::write(e.data().join("hub.db.bak-none"), "").unwrap();
    fs::write(db(&e), "not a database").unwrap();
    interrupt_a_swap(&e);

    e.install(&first, &[]);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

/// An interrupted swap without a backup or the marker (an install from before backups): the
/// database is the user's and stays as it is.
#[test]
#[ignore]
fn an_unfinished_swap_without_a_backup_keeps_the_database() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let first = installed_0_0_1(&e);
    stop(&e);
    let db_before = bytes(&db(&e)).unwrap();
    interrupt_a_swap(&e);

    e.install(&first, &[]);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    stop(&e);
    assert_eq!(bytes(&db(&e)), Some(db_before));
}

/// Backups left behind without a swap to put back are deleted; the database is untouched.
#[test]
#[ignore]
fn left_over_backups_are_deleted() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let first = installed_0_0_1(&e);
    stop(&e);
    let left = [
        "hub.db.bak",
        "hub.db-wal.bak",
        "hub.db.bak-none",
        "hub.db.bak.part",
        "hub.db-wal.bak.part",
        "hub.db.bak-none.part",
    ];
    for name in left {
        fs::write(e.data().join(name), "left over").unwrap();
    }
    assert_eq!(db_backups(&e.data()).len(), left.len());
    let db_before = bytes(&db(&e)).unwrap();

    e.install(&first, &[]);
    for name in left {
        assert!(!e.data().join(name).exists(), "{name}");
    }
    stop(&e);
    assert_eq!(bytes(&db(&e)), Some(db_before));
}

/// A fresh install over a data folder that kept its `hub.db` (`uninstall` without `--purge`),
/// whose new version upgrades the database and fails: the kept database is put back.
#[test]
#[ignore]
fn a_failed_fresh_install_puts_the_kept_database_back() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    let out = e.run(&e.exe(), &["uninstall"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(e.wait_gone(&e.bin()), "bin/ is still there");
    let db_before = bytes(&db(&e)).unwrap();

    let out = e.run(
        &e.downloaded_with("0.0.2", &["test-bump-db"]),
        &["install", "--port", &free_port().to_string()],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(!e.bin().exists());
    assert_eq!(bytes(&db(&e)), Some(db_before));
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

/// A fresh install into a folder without a database, whose new version makes one and fails:
/// that database goes with the rest.
#[test]
#[ignore]
fn a_failed_fresh_install_removes_the_database_it_made() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let out = e.run(
        &e.downloaded_with("0.0.2", &["test-bump-db"]),
        &["install", "--port", &free_port().to_string()],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(!e.bin().exists());
    for file in db_files(&e) {
        assert!(!file.exists(), "{}", file.display());
    }
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}
