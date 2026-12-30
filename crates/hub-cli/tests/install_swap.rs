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
fn update_mode_needs_an_install() {
    let e = Env::new();
    let out = e.run(&e.downloaded("0.0.2", false), &["install", "--update"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        "install --update needs an installed Alweice Hub."
    );
    assert!(!e.bin().exists());
    assert!(!e.data().join("config.json").exists());
}

#[test]
fn web_archive_needs_update_mode() {
    let e = Env::new();
    let archive = e.tmp.join("web.tar.gz");
    let out = e.run(
        &e.downloaded("0.0.2", false),
        &["install", "--web-archive", &archive.display().to_string()],
    );
    assert!(!out.status.success());
    assert_ne!(out.status.code(), Some(0));
    assert!(!e.bin().exists());
}

#[test]
#[ignore]
fn update_mode_with_the_core_running() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.install(
        &e.downloaded("0.0.1", false),
        &["--port", &port.to_string()],
    );
    let _lock = hub_client::install_lock::acquire(&e.data()).unwrap();

    let out = e.install(&e.downloaded("0.0.2", false), &["--update"]);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("Updated Alweice Hub from 0.0.1 to 0.0.2.\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "Alweice Hub 0.0.2 is running at http://127.0.0.1:{port}/.\n"
        )),
        "{stdout}"
    );
    for not in [
        "Open a new terminal",
        "Install the web app with",
        "Web app:",
    ] {
        assert!(!stdout.contains(not), "{stdout}");
    }
    assert_eq!(e.status()["runningVersion"], "0.0.2");
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
    assert!(e.olds().is_empty(), "{:?}", e.olds());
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
fn update_mode_without_the_web_archive_is_rolled_back() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    installed_0_0_1_with_web(&e);

    let out = e.run(&e.downloaded("0.0.2", false), &["install", "--update"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "Update failed at web: the web app is installed but --web-archive was not given. \
             Kept 0.0.1. Log: {}",
            e.data().join("logs").join("core.log").display()
        )
    );
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    assert_eq!(web_version(&e), "0.0.1");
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
