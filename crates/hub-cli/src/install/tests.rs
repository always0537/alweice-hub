use super::*;
use crate::autostart::LoginState;
use crate::update_result::{self, Found, UpdateResult};
use hub_platform::FakePlatform;

#[test]
fn port_values() {
    assert_eq!(parse_port("auto"), Ok(PortArg::Auto));
    assert_eq!(parse_port("7811"), Ok(PortArg::Number(7811)));
    assert_eq!(parse_port("65535"), Ok(PortArg::Number(65535)));
    for bad in ["0", "65536", "abc", "", "Auto", "-1"] {
        assert!(parse_port(bad).is_err(), "{bad}");
    }
}

#[test]
fn auto_takes_the_first_free_port() {
    assert_eq!(pick_port(7800, 100, |_| true), 7800);
    assert_eq!(pick_port(7800, 100, |p| p > 7802), 7803);
    assert_eq!(pick_port(7800, 100, |p| p == 7899), 7899);
    assert_eq!(pick_port(7800, 100, |_| false), 7899);
    assert_eq!(pick_port(65534, 100, |_| false), 65535);
    assert_eq!(pick_port(65534, 100, |p| p == 65535), 65535);
    let asked = std::cell::RefCell::new(Vec::new());
    pick_port(10, 3, |p| {
        asked.borrow_mut().push(p);
        false
    });
    assert_eq!(asked.into_inner(), vec![10, 11, 12]);
}

#[test]
fn rollback_outcome_messages() {
    const BACK: &str = "Could not go back to 0.0.1; run the install command again to repair.";
    const BACK_UNKNOWN: &str =
        "Could not go back to the previous version; run the install command again to repair.";
    let cases = [
        (false, true, None, false),
        (true, false, None, false),
        (false, false, None, false),
        (true, true, Some(false), false),
        (true, true, Some(true), true),
        (true, true, None, true),
    ];
    for (bin, db, restarted, kept) in cases {
        let case = format!("bin {bin}, db {db}, restarted {restarted:?}");
        let with_old = rollback_outcome(bin, db, restarted, Some("0.0.1"));
        let without_old = rollback_outcome(bin, db, restarted, None);
        if kept {
            assert_eq!(with_old, (true, None), "{case}");
            assert_eq!(without_old, (true, None), "{case}");
        } else {
            assert_eq!(with_old, (false, Some(BACK.to_string())), "{case}");
            assert_eq!(
                without_old,
                (false, Some(BACK_UNKNOWN.to_string())),
                "{case}"
            );
        }
    }
}

#[test]
fn a_version_that_does_not_match_fails_verify() {
    let exe = Path::new("bin").join("alweice-hub");
    assert!(check_reported(&exe, Some("0.0.2"), "0.0.2").is_ok());

    let wrong = check_reported(&exe, Some("0.0.9"), "0.0.2").unwrap_err();
    assert_eq!(wrong.step, "verify");
    assert_eq!(
        wrong.reason,
        format!("{} --version reports 0.0.9, not 0.0.2", exe.display())
    );

    let silent = check_reported(&exe, None, "0.0.2").unwrap_err();
    assert_eq!(silent.step, "verify");
    assert_eq!(
        silent.reason,
        format!("{} --version did not answer", exe.display())
    );
}

#[test]
fn an_opened_executable_is_copied_after_its_folder_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("download");
    fs::create_dir(&folder).unwrap();
    let from = folder.join("alweice-hub");
    fs::write(&from, "the new version").unwrap();
    hub_platform::make_executable(&from).unwrap();
    let permissions = fs::metadata(&from).unwrap().permissions();
    let mut opened = fs::File::open(&from).unwrap();
    fs::remove_dir_all(&folder).unwrap();

    let to = dir.path().join("installed");
    copy_opened(&mut opened, &to).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "the new version");
    assert_eq!(fs::metadata(&to).unwrap().permissions(), permissions);
}

fn ctx(p: &FakePlatform, dir: &Path) -> Ctx<'static> {
    let p: &'static FakePlatform = Box::leak(Box::new(p.clone()));
    Ctx {
        platform: p,
        data_dir: dir.join("data"),
        names: autostart::names(),
        no_systemd: false,
    }
}

fn install_of<'a>(ctx: &'a Ctx<'static>, fresh: bool) -> Install<'a, 'static> {
    Install {
        ctx,
        version: "0.0.2".to_string(),
        with_web: false,
        port: None,
        update: false,
        web_archive: None,
        fresh,
        old_version: None,
        swapped: None,
        db_backed_up: false,
        path_added: false,
        path_was_there: None,
        login_before: None,
        unit_written: false,
        started: false,
        notes: Vec::new(),
    }
}

fn installing<'a>(ctx: &'a Ctx<'static>, fresh: bool) -> Install<'a, 'static> {
    let mut install = install_of(ctx, fresh);
    let config = Config {
        autostart: true,
        ..Config::default()
    };
    install.path().unwrap();
    install.autostart(&config).unwrap();
    install
}

#[test]
fn a_failed_fresh_install_takes_back_its_path_and_login_start() {
    for run_values in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        p.state().has_run_values = run_values;
        let c = ctx(&p, dir.path());
        let bin = paths::bin_dir(&c.data_dir);
        fs::create_dir_all(&bin).unwrap();

        let mut install = installing(&c, true);
        assert_eq!(p.state().user_path, std::slice::from_ref(&bin));
        assert_eq!(autostart::state(&c), LoginState::On);

        let undone = install.undo(failure("start", "boom"));
        assert_eq!(undone.failed.reason, "boom");
        assert_eq!((undone.repair, undone.kept), (None, None));
        assert!(!bin.exists());
        assert!(p.state().user_path.is_empty());
        assert_eq!(autostart::state(&c), LoginState::Off);
        assert!(p.state().units.is_empty());
    }
}

#[test]
fn a_failed_update_keeps_the_path_and_login_start() {
    for run_values in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        p.state().has_run_values = run_values;
        let c = ctx(&p, dir.path());
        let bin = paths::bin_dir(&c.data_dir);
        fs::create_dir_all(&bin).unwrap();
        installing(&c, true);

        installing(&c, false).undo(failure("start", "boom"));
        assert!(bin.exists());
        assert_eq!(p.state().user_path, [bin]);
        assert_eq!(autostart::state(&c), LoginState::On);
    }
}

#[test]
fn only_a_way_back_that_fails_leaves_the_sessions_ended() {
    for (config, goes_back) in [("not json", false), ("{}", true)] {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        let c = ctx(&p, dir.path());
        fs::create_dir_all(paths::bin_dir(&c.data_dir)).unwrap();
        let mut install = installing(&c, false);
        fs::write(c.data_dir.join("config.json"), config).unwrap();
        let was_running = !goes_back;
        install.swapped = Some((Some("0.0.1".to_string()), was_running));

        let undone = install.undo(failure("start", "boom"));
        assert_eq!(undone.repair.is_none(), goes_back);
        assert_eq!(c.data_dir.join(NO_RETURN_FILE).exists(), !goes_back);
    }
}

const DB_FILES: [&str; 3] = ["hub.db", "hub.db-wal", "hub.db-shm"];
const DB_BACKUPS: [&str; 6] = [
    "hub.db.bak",
    "hub.db-wal.bak",
    "hub.db.bak-none",
    "hub.db.bak.part",
    "hub.db-wal.bak.part",
    "hub.db.bak-none.part",
];

struct Installed {
    _dir: tempfile::TempDir,
    p: FakePlatform,
    c: Ctx<'static>,
}

impl Installed {
    fn new() -> Installed {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        let c = ctx(&p, dir.path());
        fs::create_dir_all(paths::installed_web_dir(&c.data_dir)).unwrap();
        fs::write(Installed::web_page(&c), "old web").unwrap();
        fs::write(Installed::version_file(&c), "0.0.1\n").unwrap();
        fs::write(paths::installed_exe(&c.data_dir), "old exe").unwrap();
        fs::write(c.data_dir.join("hub.db"), "old database").unwrap();
        Installed { _dir: dir, p, c }
    }

    fn without_a_database() -> Installed {
        let installed = Installed::new();
        fs::remove_file(installed.c.data_dir.join("hub.db")).unwrap();
        installed
    }

    fn web_page(c: &Ctx) -> PathBuf {
        paths::installed_web_dir(&c.data_dir).join("index.html")
    }

    fn version_file(c: &Ctx) -> PathBuf {
        paths::bin_dir(&c.data_dir).join("VERSION")
    }

    fn put_the_new_version_in(&self) {
        for member in set_members(&self.c.data_dir) {
            if member.exists() {
                fs::rename(&member, old_of(&member)).unwrap();
            }
        }
        fs::write(paths::installed_exe(&self.c.data_dir), "new exe").unwrap();
    }

    fn there(&self, names: &[&'static str]) -> Vec<&'static str> {
        let is_there = |name: &&&str| self.c.data_dir.join(name).exists();
        names.iter().filter(is_there).copied().collect()
    }

    fn database(&self) -> Option<String> {
        fs::read_to_string(self.c.data_dir.join("hub.db")).ok()
    }

    fn assert_is_the_old_version(&self) {
        let read = |path: PathBuf| fs::read_to_string(path).unwrap();
        assert_eq!(read(paths::installed_exe(&self.c.data_dir)), "old exe");
        assert_eq!(read(Installed::version_file(&self.c)), "0.0.1\n");
        assert_eq!(read(Installed::web_page(&self.c)), "old web");
        assert_eq!(olds(&self.c.data_dir), Vec::<PathBuf>::new());
    }
}

#[test]
fn a_lone_old_web_app_is_put_back() {
    let i = Installed::new();
    let web = paths::installed_web_dir(&i.c.data_dir);
    fs::rename(&web, old_of(&web)).unwrap();
    delete_olds(&i.c.data_dir);
    i.assert_is_the_old_version();
}

#[test]
fn a_swap_stopped_before_the_executable_keeps_the_web_app() {
    let i = Installed::new();
    let version = Installed::version_file(&i.c);
    fs::rename(&version, old_of(&version)).unwrap();
    assert_eq!(recover(&i.c).unwrap(), Recovered::PutBack);
    i.assert_is_the_old_version();
}

#[test]
fn port_auto_over_an_install_changes_nothing() {
    let i = Installed::new();
    let port = 7811;
    let set = Config {
        port,
        ..Config::default()
    };
    core_config::set(&i.c.data_dir, Key::Port, &set).unwrap();
    let file = i.c.data_dir.join("config.json");
    let before = fs::read(&file).unwrap();

    let mut install = install_of(&i.c, false);
    install.port = Some(PortArg::Auto);
    assert_eq!(install.config().unwrap().port, port);
    assert_eq!(fs::read(&file).unwrap(), before);

    for silent in [None, Some(PortArg::Auto), Some(PortArg::Number(port))] {
        assert_eq!(port_stays(silent, port), None, "{silent:?}");
    }
    assert_eq!(
        port_stays(Some(PortArg::Number(7812)), port).as_deref(),
        Some("Port is already set to 7811; change it with alweice-hub config set port 7812.")
    );
}

#[test]
fn a_path_step_that_fails_halfway_is_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().user_path_add_fails_halfway = true;
    let c = ctx(&p, dir.path());
    let bin = paths::bin_dir(&c.data_dir);
    fs::create_dir_all(&bin).unwrap();

    let mut install = install_of(&c, true);
    let failed = install.path().unwrap_err();
    assert_eq!(p.state().user_path, std::slice::from_ref(&bin));
    let undone = install.undo(failed);
    let line = failure_line(&c, &undone.failed, false);
    assert!(line.starts_with("Install failed at path: "), "{line}");
    assert!(p.state().user_path.is_empty());
    assert!(!bin.exists());
}

#[test]
fn a_backup_that_fails_changes_nothing() {
    let i = Installed::new();
    let wal = i.c.data_dir.join("hub.db-wal");
    fs::create_dir(&wal).unwrap();

    let mut install = install_of(&i.c, false);
    let failed = install.swap().unwrap_err();
    let undone = install.undo(failed);
    let line = failure_line(&i.c, &undone.failed, false);
    let start = format!("Install failed at backup: {}: ", wal.display());
    assert!(line.starts_with(&start), "{line}");
    assert!(line.contains("Kept 0.0.1."), "{line}");
    assert_eq!(undone.repair, None);
    assert!(i.there(&DB_BACKUPS).is_empty());
    i.assert_is_the_old_version();
    assert_eq!(i.database().as_deref(), Some("old database"));
}

fn fail_after_the_new_version_made_a_database(i: &Installed, fresh: bool) {
    let mut install = install_of(&i.c, fresh);
    install.swapped = Some(((!fresh).then(|| "0.0.1".to_string()), false));
    backup_db(&i.c.data_dir).unwrap();
    install.db_backed_up = true;
    i.put_the_new_version_in();
    for name in DB_FILES {
        fs::write(i.c.data_dir.join(name), "new database").unwrap();
    }
    let undone = install.undo(failure("start", "boom"));
    assert_eq!(undone.repair, None);
    assert!(i.there(&DB_FILES).is_empty());
    assert!(i.there(&DB_BACKUPS).is_empty());
}

#[test]
fn a_database_the_new_version_made_is_removed() {
    let i = Installed::without_a_database();
    fail_after_the_new_version_made_a_database(&i, false);
    i.assert_is_the_old_version();
}

#[test]
fn a_failed_fresh_install_removes_the_database_it_made() {
    let i = Installed::without_a_database();
    fs::remove_dir_all(paths::bin_dir(&i.c.data_dir)).unwrap();
    fs::create_dir(paths::bin_dir(&i.c.data_dir)).unwrap();
    fail_after_the_new_version_made_a_database(&i, true);
    assert!(!paths::bin_dir(&i.c.data_dir).exists());
}

#[test]
fn a_swap_without_a_database_leaves_no_marker() {
    let i = Installed::without_a_database();
    backup_db(&i.c.data_dir).unwrap();
    assert_eq!(i.there(&DB_BACKUPS), ["hub.db.bak-none"]);
    delete_db_backups(&i.c.data_dir).unwrap();
    assert!(i.there(&DB_BACKUPS).is_empty());
}

#[test]
fn an_unfinished_swap_drops_only_a_database_the_new_version_made() {
    for (marker, left) in [(true, None), (false, Some("a database"))] {
        let i = Installed::without_a_database();
        if marker {
            backup_db(&i.c.data_dir).unwrap();
        }
        fs::write(i.c.data_dir.join("hub.db"), "a database").unwrap();
        i.put_the_new_version_in();

        assert_eq!(recover(&i.c).unwrap(), Recovered::PutBack);
        assert_eq!(i.database().as_deref(), left);
        assert!(i.there(&DB_BACKUPS).is_empty());
        i.assert_is_the_old_version();
    }
}

#[test]
fn left_over_backups_are_deleted() {
    let i = Installed::new();
    for name in DB_BACKUPS {
        fs::write(i.c.data_dir.join(name), "left over").unwrap();
    }
    assert_eq!(recover(&i.c).unwrap(), Recovered::Nothing);
    assert!(i.there(&DB_BACKUPS).is_empty());
    i.assert_is_the_old_version();
    assert_eq!(i.database().as_deref(), Some("old database"));
}

#[test]
fn update_mode_failures_say_update_failed() {
    let i = Installed::new();
    i.put_the_new_version_in();
    let mut install = install_of(&i.c, false);
    install.update = true;
    install.swapped = Some((Some("0.0.1".to_string()), false));
    let undone = install.undo(failure("start", "boom."));
    let log = paths::log_file(&i.c.data_dir);
    for (update, what) in [(true, "Update"), (false, "Install")] {
        assert_eq!(
            failure_line(&i.c, &undone.failed, update),
            format!(
                "{what} failed at start: boom. Kept 0.0.1. Log: {}",
                log.display()
            )
        );
    }
    i.assert_is_the_old_version();
    assert!(i.p.state().spawned.is_empty());
}

#[test]
fn a_rollback_that_failed_is_recorded() {
    let i = Installed::new();
    i.put_the_new_version_in();
    fs::write(i.c.data_dir.join("config.json"), "not json").unwrap();
    let mut install = install_of(&i.c, false);
    install.update = true;
    install.swapped = Some((Some("0.0.1".to_string()), true));
    let undone = install.undo(failure("start", "boom"));
    let file = i.c.data_dir.join(update_result::FILE);
    let record = Record::that_goes_on(Some(&file));
    let code = fail(
        &i.c,
        &record,
        &undone.failed,
        true,
        undone.repair,
        undone.kept,
    );
    assert_eq!(code, ExitCode::FAILURE);
    let log = log_text(&i.c);
    let failed = Failed {
        step: Some("start".to_string()),
        message: format!(
            "Update failed at start: boom. Log: {log}\n\
             Could not go back to 0.0.1; run the install command again to repair."
        ),
        log: Some(log),
        kept: None,
        rollback_failed: true,
    };
    assert_eq!(
        update_result::read(&file),
        Found::Ended(UpdateResult::Failed(failed))
    );
    assert!(i.c.data_dir.join(NO_RETURN_FILE).is_file());
}
