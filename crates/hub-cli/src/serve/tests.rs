use hub_client::release::SignatureError;
use hub_platform::FakePlatform;

use super::*;

#[test]
fn only_a_release_that_could_not_be_asked_is_unavailable() {
    let status = |status| ReleaseError::Status {
        url: "u".into(),
        status,
    };
    for e in [
        status(404),
        ReleaseError::Signature(SignatureError::Missing),
        ReleaseError::Signature(SignatureError::Mismatch),
        ReleaseError::Sums("line 1".into()),
    ] {
        let why = e.to_string();
        assert_eq!(release_of(Err(e)), Release::NotReleased(why));
    }
    for e in [
        status(503),
        ReleaseError::Network {
            url: "u".into(),
            message: "down".into(),
        },
    ] {
        let why = e.to_string();
        assert_eq!(release_of(Err(e)), Release::Unavailable(why));
    }
    let sums = [("alweice-hub-x", "a"), ("install.sh", "b")]
        .map(|(name, hash)| (name.to_string(), hash.to_string()));
    assert_eq!(
        release_of(Ok(sums.into())),
        Release::Hashes(vec!["a".into()])
    );
}

#[test]
fn the_client_speaks_the_core_s_api_version() {
    assert_eq!(hub_client::API_VERSION, API_VERSION);
}

fn updater() -> (tempfile::TempDir, InstalledUpdater) {
    let dir = tempfile::tempdir().unwrap();
    let updater = InstalledUpdater {
        platform: Arc::new(FakePlatform::new(dir.path())),
        data_dir: dir.path().join("data"),
        asking: Mutex::default(),
    };
    std::fs::create_dir(&updater.data_dir).unwrap();
    (dir, updater)
}

#[test]
fn each_step_runs_its_command() {
    let (_dir, updater) = updater();
    let version = Version::parse("0.22.0").unwrap();
    let order = |step, by| Order { step, by };
    for (order, more) in [
        (Order::default(), &[][..]),
        (
            order(Step::Prepare, by_of(AskedBy::Web)),
            &["--prepare", "--by", "web"],
        ),
        (
            order(Step::Prepare, by_of(AskedBy::Command)),
            &["--prepare"],
        ),
        (
            order(Step::Install(version), by_of(AskedBy::Hub)),
            &["--prepared", "0.22.0", "--by", "hub"],
        ),
    ] {
        let cmd = updater.background_command(order);
        assert_eq!(cmd.get_program(), paths::installed_exe(&updater.data_dir));
        let mut args = vec!["update", "--background"];
        args.extend(more);
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), args);
        let folder = ("HUB_DATA_DIR".as_ref(), Some(updater.data_dir.as_os_str()));
        assert_eq!(cmd.get_envs().collect::<Vec<_>>(), [folder]);
    }
    let not_a_version = updater.install("newest", AskedBy::Web);
    assert!(matches!(not_a_version, Err(StartFailure::Other(_))));
}

#[test]
fn the_lock_tells_an_install() {
    let (_dir, updater) = updater();
    updater.discard();
    assert!(!updater.data_dir.join(install_lock::LOCK_FILE).exists());
    let ready = update::ready_dir(&updater.data_dir);
    std::fs::create_dir(&ready).unwrap();
    let held = install_lock::acquire(&updater.data_dir).unwrap();
    assert!(updater.installing());
    updater.discard();
    assert!(ready.exists());
    drop(held);
    assert!(!updater.installing());
    updater.discard();
    assert!(!ready.exists());

    std::fs::remove_dir_all(&updater.data_dir).unwrap();
    std::fs::create_dir_all(updater.data_dir.join(install_lock::LOCK_FILE)).unwrap();
    assert!(!updater.installing());
    let log = std::fs::read_to_string(paths::log_file(&updater.data_dir)).unwrap();
    assert!(
        log.contains("Couldn't tell whether an install runs: "),
        "{log}"
    );
}

#[test]
fn how_far_an_update_is() {
    let (_dir, updater) = updater();
    let running = |more: &str| {
        let at = hub_platform::FAKE_STARTED_AT;
        format!(r#"{{"status":"running","pid":7,"startedAt":{at}{more}}}"#)
    };
    let to = "0.22.0".to_string();
    let up_to_date = UpdateResult::UpToDate {
        version: to.clone(),
    };
    for (written, by, stage) in [
        (
            running(r#","phase":"preparing","by":"web""#),
            AskedBy::Web,
            Stage::Preparing,
        ),
        (running(r#","by":"hub""#), AskedBy::Hub, Stage::Installing),
        (running(""), AskedBy::Command, Stage::Installing),
        (
            r#"{"status":"ready","to":"0.22.0","by":"web"}"#.to_string(),
            AskedBy::Web,
            Stage::Ready { to },
        ),
        (
            r#"{"status":"up_to_date","version":"0.22.0"}"#.to_string(),
            AskedBy::Command,
            Stage::Ended(up_to_date),
        ),
    ] {
        std::fs::write(updater.data_dir.join(update_result::FILE), written).unwrap();
        assert_eq!(updater.result(), Some(Progress { by, stage }));
    }
    let of_a_dead_process =
        |more: &str| format!(r#"{{"status":"running","pid":7,"startedAt":1{more}}}"#);
    for (written, stage) in [
        (
            of_a_dead_process(r#","phase":"preparing""#),
            Stage::PreparingCutOff,
        ),
        (
            of_a_dead_process(""),
            Stage::Ended(UpdateResult::failed(update_result::ENDED_WITHOUT_RESULT)),
        ),
    ] {
        std::fs::write(updater.data_dir.join(update_result::FILE), written).unwrap();
        assert_eq!(updater.result().unwrap().stage, stage);
    }
}

#[cfg(feature = "test-hooks")]
mod checking {
    use super::*;

    use hub_client::testing::fake_release::FakeRelease;

    fn set_update_check(updater: &InstalledUpdater, on: bool) {
        let config = serde_json::json!({ "updateCheck": on });
        std::fs::write(updater.data_dir.join("config.json"), config.to_string()).unwrap();
    }

    #[test]
    fn update_check_off_does_not_check() {
        let (_dir, updater) = updater();
        let server = FakeRelease::start();
        server.put_latest("0.4.0");
        let file = updater.data_dir.join(update_check::UPDATE_FILE);

        set_update_check(&updater, false);
        updater.check_at(Some(server.latest_url()));
        assert_eq!(server.requests(), Vec::<String>::new());
        assert!(!file.exists());

        set_update_check(&updater, true);
        updater.check_at(Some(server.latest_url()));
        assert_eq!(server.requests(), ["/latest.json"]);
        assert_eq!(updater.latest().as_deref(), Some("0.4.0"));
    }

    #[test]
    fn a_failed_check_keeps_update_json_and_logs() {
        let (_dir, updater) = updater();
        let server = FakeRelease::start();
        let file = updater.data_dir.join(update_check::UPDATE_FILE);
        let before = r#"{"latest":"0.3.5"}"#;
        std::fs::write(&file, before).unwrap();

        updater.check_at(Some(server.latest_url()));
        assert_eq!(server.requests(), ["/latest.json"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        assert_eq!(updater.latest().as_deref(), Some("0.3.5"));
        let log = std::fs::read_to_string(paths::log_file(&updater.data_dir)).unwrap();
        assert!(log.contains("Update check failed: "), "{log}");
    }
}
