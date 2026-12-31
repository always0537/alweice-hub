#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::install_env::{Env, db_backups, real_os};
use common::{free_port, sidecar, text};

fn bytes(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

fn installed_0_0_1(e: &Env) -> PathBuf {
    let first = e.downloaded("0.0.1", false);
    e.install(&first, &["--port", &free_port().to_string()]);
    first
}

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

fn db_files(e: &Env) -> [PathBuf; 3] {
    [db(e), wal(e), e.data().join("hub.db-shm")]
}

fn interrupt_a_swap(e: &Env) {
    let exe = e.exe();
    let old = |p: &Path| PathBuf::from(format!("{}.old", p.display()));
    fs::rename(&exe, old(&exe)).unwrap();
    let version_file = sidecar(&exe, "test-version");
    fs::rename(&version_file, old(&version_file)).unwrap();
    common::copy_this_build(&exe);
    fs::write(&version_file, "0.0.2").unwrap();
}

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

#[test]
#[ignore]
fn update_mode_does_not_start_a_stopped_core() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);
    stop(&e);
    let db_before = bytes(&db(&e));
    assert!(db_before.is_some());

    let out = e.install(&e.downloaded("0.0.2", false), &["--update"]);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("Updated Alweice Hub from 0.0.1 to 0.0.2.\n"),
        "{stdout}"
    );
    assert!(!stdout.contains("is running at"), "{stdout}");
    assert_eq!(e.status()["running"], false);
    assert_eq!(e.installed_version(), "0.0.2");
    assert_eq!(bytes(&db(&e)), db_before);
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

fn installed_0_0_1_with_web(e: &Env) {
    e.publish_web("0.0.1");
    e.install(
        &e.downloaded("0.0.1", false),
        &["--port", &free_port().to_string(), "--with-web"],
    );
}

fn web_version(e: &Env) -> String {
    fs::read_to_string(e.bin().join("alweice-web").join("version.txt"))
        .unwrap()
        .trim()
        .to_string()
}

#[test]
#[ignore]
fn update_mode_unpacks_the_given_web_archive() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1_with_web(&e);
    let archive = e.tmp.join("web-0.0.2.tar.gz");
    fs::write(&archive, common::web_tarball("0.0.2")).unwrap();

    e.install(
        &e.downloaded("0.0.2", false),
        &["--update", "--web-archive", &archive.display().to_string()],
    );
    assert_eq!(web_version(&e), "0.0.2");
    let requests = e.server.requests();
    assert!(
        !requests.iter().any(|r| r == "/v0.0.2/alweice-web.tar.gz"),
        "{requests:?}"
    );
}

#[test]
#[ignore]
fn update_mode_failures_say_update_failed() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1(&e);

    let out = e.run(
        &e.downloaded_with("0.0.2", &["test-bump-db"]),
        &["install", "--update"],
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.starts_with("Update failed at start: "), "{stderr}");
    assert!(stderr.contains("Kept 0.0.1."), "{stderr}");
    assert!(stderr.contains(". Log: "), "{stderr}");
    assert!(!stderr.contains("Install failed"), "{stderr}");
    assert_eq!(e.status()["runningVersion"], "0.0.1");
}
