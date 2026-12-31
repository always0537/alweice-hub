use super::*;

fn install_failed() -> UpdateResult {
    UpdateResult::Failed(Failed {
        step: Some("install".to_string()),
        message: "The new version's install step failed.".to_string(),
        log: None,
        kept: None,
        rollback_failed: false,
    })
}

#[test]
fn a_successful_install_is_done() {
    let running = Found::Running {
        pid: 1,
        started_at: 2,
        preparing: false,
    };
    assert_eq!(
        after_install(Some(0), &running, "0.0.1", "0.0.2"),
        Some(UpdateResult::Done {
            from: Some("0.0.1".to_string()),
            to: "0.0.2".to_string()
        })
    );
}

#[test]
fn a_failed_install_that_left_running_gets_a_failure() {
    let running = Found::Running {
        pid: 1,
        started_at: 2,
        preparing: false,
    };
    for code in [Some(1), Some(101), None] {
        assert_eq!(
            after_install(code, &running, "0.0.1", "0.0.2"),
            Some(install_failed()),
            "{code:?}"
        );
    }
    for found in [Found::Missing, Found::Unreadable] {
        assert_eq!(
            after_install(Some(1), &found, "0.0.1", "0.0.2"),
            Some(install_failed()),
            "{found:?}"
        );
    }
}

#[test]
fn a_failure_the_install_wrote_stays() {
    let written = Found::Ended(UpdateResult::Failed(Failed {
        step: Some("start".to_string()),
        message: "Update failed at start: x. Kept 0.0.1. Log: /l".to_string(),
        log: Some("/l".to_string()),
        kept: Some("0.0.1".to_string()),
        rollback_failed: false,
    }));
    assert_eq!(after_install(Some(1), &written, "0.0.1", "0.0.2"), None);
}

mod background {
    use super::*;

    use hub_platform::FakePlatform;
    use hub_platform::Platform;

    use crate::autostart;

    const SHORT: Duration = Duration::from_millis(300);

    fn ctx(p: &FakePlatform) -> (tempfile::TempDir, Ctx<'_>) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_path_buf();
        fs_write(
            &data.join(update_result::FILE),
            r#"{"status":"done","from":"0.0.0","to":"0.0.1"}"#,
        );
        let ctx = Ctx {
            platform: p,
            data_dir: data,
            names: autostart::names(),
            no_systemd: false,
        };
        (dir, ctx)
    }

    fn fs_write(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn starts_the_installed_update_with_the_result_file() {
        for managed in [false, true] {
            let p = FakePlatform::new("/h");
            let (_dir, ctx) = ctx(&p);
            if managed {
                p.write_user_unit(&ctx.names.service, "[Service]").unwrap();
            }
            assert_eq!(ctx.service_managed(), managed);
            let installed = paths::installed_exe(&ctx.data_dir);
            let file = ctx.data_dir.join(update_result::FILE);

            let started = Instant::now();
            let result = start_in_background(&ctx, &installed, Order::default(), SHORT);
            assert_eq!(result, Err("The update did not start.".to_string()));
            assert!(started.elapsed() >= SHORT);
            assert!(!file.exists(), "the old result is deleted, none written");
            let spawned = p.state().spawned.clone();
            assert_eq!(spawned.len(), 1);
            assert_eq!(spawned[0].exe, installed);
            assert_eq!(
                spawned[0].args,
                vec![
                    OsString::from("update"),
                    OsString::from("--result-file"),
                    file.into_os_string(),
                ]
            );
            assert_eq!(spawned[0].cwd, ctx.data_dir);
            assert!(spawned[0].env_remove.is_empty());
            assert_eq!(spawned[0].under_service, Some(managed));
        }
    }

    #[test]
    fn a_start_that_fails_is_said_at_once() {
        let p = FakePlatform::new("/h");
        p.state().spawn_outside_service_fails = true;
        let (_dir, ctx) = ctx(&p);
        let installed = paths::installed_exe(&ctx.data_dir);
        let started = Instant::now();
        let result =
            start_in_background(&ctx, &installed, Order::default(), Duration::from_secs(10));
        assert!(started.elapsed() < Duration::from_secs(5));
        let message = result.unwrap_err();
        assert!(message.contains("systemd-run"), "{message}");
    }

    pub fn write_when_started(p: &FakePlatform, file: PathBuf, text: &'static str) {
        let p = p.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while p.state().spawned.is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            fs_write(&file, text);
        });
    }

    #[test]
    fn prints_what_the_update_wrote_first() {
        let p = FakePlatform::new("/h");
        let (_dir, ctx) = ctx(&p);
        let file = ctx.data_dir.join(update_result::FILE);
        write_when_started(
            &p,
            file,
            r#"{"status":"running","pid":4321,"startedAt":1765700000123}"#,
        );
        let installed = paths::installed_exe(&ctx.data_dir);
        assert_eq!(
            start_in_background(&ctx, &installed, Order::default(), Duration::from_secs(10)),
            Ok(r#"{"status":"running","pid":4321,"startedAt":1765700000123}"#.to_string())
        );
    }

    #[test]
    fn an_unreadable_file_is_shown_as_a_failure() {
        let p = FakePlatform::new("/h");
        let (_dir, ctx) = ctx(&p);
        let file = ctx.data_dir.join(update_result::FILE);
        write_when_started(&p, file, "not json");
        let installed = paths::installed_exe(&ctx.data_dir);
        assert_eq!(
            start_in_background(&ctx, &installed, Order::default(), Duration::from_secs(10)),
            Ok(r#"{"status":"failed","step":null,"message":"Unreadable update result.","log":null,"kept":null,"rollbackFailed":false}"#.to_string())
        );
    }
}

#[test]
fn a_ready_download_does_not_say_how_the_install_ended() {
    let ready = Found::Ended(UpdateResult::Ready {
        to: "0.0.2".to_string(),
    });
    assert_eq!(
        after_install(Some(1), &ready, "0.0.1", "0.0.2"),
        Some(install_failed())
    );
}

#[cfg(feature = "test-hooks")]
mod prepared {
    use super::*;

    use hub_client::install_lock;
    use hub_client::testing::fake_release::FakeRelease;
    use hub_client::testing::release::publish;
    use hub_client::testing::signer::TestSigner;
    use hub_platform::FakePlatform;

    use crate::autostart;

    const EXE: &[u8] = b"the new version";

    pub struct Hub {
        _dir: tempfile::TempDir,
        pub p: FakePlatform,
        pub data: PathBuf,
        pub server: FakeRelease,
        pub signer: TestSigner,
    }

    pub fn asset() -> &'static str {
        hub_platform::release_asset_name().unwrap()
    }

    impl Hub {
        pub fn new(published: &str) -> Hub {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let bin = paths::bin_dir(&data);
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("VERSION"), "0.0.1\n").unwrap();
            let (server, signer) = (FakeRelease::start(), TestSigner::from_seed([1; 32]));
            publish(&server, &signer, published, asset(), EXE, false, &[]);
            let p = FakePlatform::new(dir.path());
            Hub {
                _dir: dir,
                p,
                data,
                server,
                signer,
            }
        }

        pub fn with<T>(&self, run: impl FnOnce(&Ctx, &Record, &Releases) -> T) -> T {
            let ctx = Ctx {
                platform: &self.p,
                data_dir: self.data.clone(),
                names: autostart::names(),
                no_systemd: false,
            };
            let file = self.data.join(update_result::FILE);
            let (url, base) = (self.server.latest_url(), self.server.base());
            let key = Some(self.signer.public_key());
            let releases = Releases {
                latest: &|| release::latest_version_from(&url, release::LATEST_TIMEOUTS),
                download: &|version, required, optional, dir| {
                    release::download_verified_from(&base, key, version, required, optional, dir)
                },
            };
            run(&ctx, &Record::new(Some(&file), By::Web), &releases)
        }

        fn prepare(&self) -> UpdateResult {
            let _ = self.with(prepare);
            let (by, found) = update_result::read_with_by(&self.data.join(update_result::FILE));
            assert_eq!(by, By::Web);
            let Found::Ended(result) = found else {
                panic!("{found:?}");
            };
            result
        }

        fn ready(&self) -> PathBuf {
            ready_dir(&self.data)
        }
    }

    fn failed_at(result: &UpdateResult) -> (Option<&str>, &str) {
        let UpdateResult::Failed(failed) = result else {
            panic!("{result:?}");
        };
        (failed.step.as_deref(), &failed.message)
    }

    fn is_ready() -> UpdateResult {
        UpdateResult::Ready {
            to: "0.0.2".to_string(),
        }
    }

    #[test]
    fn preparing_that_ends_early() {
        let nothing_new = Hub::new("0.0.1");
        let version = "0.0.1".to_string();
        assert_eq!(nothing_new.prepare(), UpdateResult::UpToDate { version });
        assert!(!nothing_new.ready().exists());

        let no_download = Hub::new("0.0.2");
        no_download.server.not_found("0.0.2", asset());
        let result = no_download.prepare();
        let (step, message) = failed_at(&result);
        assert_eq!(step, Some("download"));
        let start = "Update failed at download: Download failed: ";
        assert!(message.starts_with(start), "{message}");
        assert!(!no_download.ready().exists());

        let mut others = Hub::new("0.0.2");
        others.signer = TestSigner::from_seed([2; 32]);
        let result = others.prepare();
        let (step, message) = failed_at(&result);
        assert_eq!(step, Some("verify"));
        let start = "Update failed at verify: The signature in SHA256SUMS.sig does not match";
        assert!(message.starts_with(start), "{message}");
        assert_eq!(message.lines().last(), Some(KEY_HINT));
        assert!(!others.ready().exists());
    }

    #[test]
    fn preparing_starts_clean() {
        let hub = Hub::new("0.0.2");
        std::fs::create_dir_all(hub.ready()).unwrap();
        let left = hub.ready().join("left-over");
        std::fs::write(&left, "x").unwrap();
        assert_eq!(hub.prepare(), is_ready());
        assert!(!left.exists());
        assert_eq!(std::fs::read(hub.ready().join(asset())).unwrap(), EXE);

        publish(&hub.server, &hub.signer, "0.0.1", asset(), EXE, false, &[]);
        let version = "0.0.1".to_string();
        assert_eq!(hub.prepare(), UpdateResult::UpToDate { version });
        assert!(!hub.ready().exists());
    }

    #[test]
    fn a_command_and_a_prepared_update_stay_apart() {
        let hub = Hub::new("0.0.2");
        let of_a_command = update_dir(&hub.data);
        std::fs::create_dir_all(&of_a_command).unwrap();
        std::fs::write(of_a_command.join("half"), "x").unwrap();
        assert_eq!(hub.prepare(), is_ready());
        assert!(of_a_command.join("half").exists());

        hub.with(|ctx, _, releases| {
            let wanted = Wanted::now(ctx, "download").ok().unwrap();
            let new = Version::parse("0.0.2").unwrap();
            let done = download(&wanted, &new, &of_a_command, releases);
            assert!(done.is_ok());
        });
        assert!(!of_a_command.join("half").exists());
        assert!(hub.ready().join(asset()).exists());

        let of_the_command = install_lock::acquire(&hub.data).unwrap();
        assert_eq!(failed_at(&hub.prepare()), (None, install_lock::BUSY));
        drop(of_the_command);
        assert!(hub.ready().join(asset()).exists());
        assert!(of_a_command.join(asset()).exists());
    }

    #[test]
    fn only_a_newer_version_is_installed_outside() {
        for (published, starts) in [("0.0.1", false), ("0.0.2", true)] {
            let hub = Hub::new(published);
            if starts {
                let file = hub.data.join(update_result::FILE);
                let running = r#"{"status":"running","pid":1,"startedAt":2}"#;
                super::background::write_when_started(&hub.p, file, running);
            }
            let installed = paths::installed_exe(&hub.data);
            let started = hub.with(|ctx, _, releases| start_outside(ctx, 77, &installed, releases));
            let to = started.map(|started| started.map(|started| started.to));
            assert_eq!(to, Ok(starts.then(|| Version::parse("0.0.2").unwrap())));
            let spawned = hub.p.state().spawned.clone();
            assert_eq!(spawned.len(), usize::from(starts));
            for spawned in spawned {
                assert_eq!(spawned.beside, Some(77));
                let removed = ["ALWEICE_HUB_TERMINAL", "ALWEICE_HUB_SESSION"];
                assert_eq!(spawned.env_remove, removed);
            }
        }
    }

    #[test]
    fn what_was_prepared_is_not_trusted() {
        type Change = fn(&Hub);
        let changes: [(&str, Change); 3] = [
            ("changed", |hub| {
                std::fs::write(hub.ready().join(asset()), "another").unwrap();
            }),
            ("gone", |hub| {
                std::fs::remove_file(hub.ready().join(asset())).unwrap();
            }),
            ("all gone", |hub| {
                std::fs::remove_dir_all(hub.ready()).unwrap();
            }),
        ];
        let again = |hub: &Hub, version: &str| {
            let key = Some(hub.signer.public_key());
            let version = Version::parse(version).unwrap();
            hub.with(|ctx, _, _| {
                let wanted = Wanted::now(ctx, "verify").ok().unwrap();
                verify_again(&wanted, &version, &hub.ready(), key).map_err(|f| f.step)
            })
        };
        let untouched = Hub::new("0.0.2");
        assert_eq!(untouched.prepare(), is_ready());
        assert_eq!(again(&untouched, "0.0.2"), Ok(()));
        assert_eq!(again(&untouched, "0.0.3"), Err("verify"));
        for (name, change) in changes {
            let hub = Hub::new("0.0.2");
            assert_eq!(hub.prepare(), is_ready());
            change(&hub);
            assert_eq!(again(&hub, "0.0.2"), Err("verify"), "{name}");
        }
    }
}

#[cfg(feature = "test-hooks")]
mod whole {
    use super::prepared::{Hub, asset};
    use super::*;

    use hub_client::install_lock;
    use hub_client::testing::fake_release::FakeRelease;
    use hub_client::testing::release::publish;
    use hub_client::testing::signer::TestSigner;
    use serde_json::{Value, json};

    const OLD_RESULT: &str = r#"{"status":"done","from":"0.0.0","to":"0.0.1"}"#;

    fn installed(latest: &str) -> Hub {
        let hub = Hub::new(latest);
        std::fs::write(paths::installed_exe(&hub.data), "installed").unwrap();
        std::fs::write(hub.data.join("hub.db"), "a database").unwrap();
        hub
    }

    fn installed_as(version: Option<&str>) -> Hub {
        let hub = installed("0.0.2");
        let file = paths::bin_dir(&hub.data).join("VERSION");
        match version {
            Some(version) => std::fs::write(file, version).unwrap(),
            None => std::fs::remove_file(file).unwrap(),
        }
        hub
    }

    fn file(hub: &Hub) -> PathBuf {
        hub.data.join(update_result::FILE)
    }

    fn result(hub: &Hub) -> Value {
        serde_json::from_str(&std::fs::read_to_string(file(hub)).unwrap()).unwrap()
    }

    fn contents(hub: &Hub) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(paths::bin_dir(&hub.data))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .chain([hub.data.join("hub.db")])
            .map(|path| {
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        files.sort();
        files
    }

    fn update_to(hub: &Hub, releases: &Releases) -> ExitCode {
        hub.with(|ctx, _, _| {
            run_with(ctx, Some(&file(hub)), Order::default(), releases, |ctx| {
                Ok(paths::installed_exe(&ctx.data_dir))
            })
        })
    }

    fn update_changes_nothing(hub: &Hub, releases: Option<&Releases>) -> (ExitCode, Value) {
        let before = contents(hub);
        let code = match releases {
            Some(releases) => update_to(hub, releases),
            None => hub.with(|_, _, releases| update_to(hub, releases)),
        };
        assert_eq!(contents(hub), before);
        assert!(!update_dir(&hub.data).exists());
        assert!(hub.p.state().spawned.is_empty());
        (code, result(hub))
    }

    fn fails(hub: &Hub, releases: Option<&Releases>) -> Value {
        let (code, found) = update_changes_nothing(hub, releases);
        assert_eq!(code, ExitCode::FAILURE);
        found
    }

    fn failed(step: Option<&str>, message: &str, log: Option<String>) -> Value {
        json!({
            "status": "failed",
            "step": step,
            "message": message,
            "log": log,
            "kept": null,
            "rollbackFailed": false,
        })
    }

    fn assert_failed_at(hub: &Hub, step: &str) -> Vec<String> {
        let found = fails(hub, None);
        let message = found["message"].as_str().unwrap();
        let log = paths::log_file(&hub.data).display().to_string();
        assert_eq!(found, failed(Some(step), message, Some(log.clone())));
        let lines: Vec<String> = message.lines().map(str::to_string).collect();
        let start = format!("Update failed at {step}: ");
        assert!(lines[0].starts_with(&start), "{message}");
        assert!(lines[0].ends_with(&format!(". Log: {log}")), "{message}");
        lines
    }

    #[test]
    fn update_does_nothing_when_not_behind() {
        for (version, said) in [
            ("0.0.2", "Alweice Hub 0.0.2 is up to date."),
            (
                "0.0.3",
                "Alweice Hub 0.0.3 is newer than the latest release 0.0.2; nothing to do.",
            ),
        ] {
            let hub = installed_as(Some(version));
            let (code, found) = update_changes_nothing(&hub, None);
            assert_eq!(code, ExitCode::SUCCESS);
            assert_eq!(found, json!({"status": "up_to_date", "version": version}));
            assert_eq!(hub.server.requests(), ["/latest.json"]);
            let [version, latest] = [version, "0.0.2"].map(|v| Version::parse(v).unwrap());
            assert_eq!(nothing_newer(&version, &latest), said);
        }
    }

    #[test]
    fn update_without_a_latest_version_fails() {
        let no_address = Releases {
            latest: &|| Err(ReleaseError::NoLatestUrl),
            ..PUBLISHED
        };
        for releases in [None, Some(&no_address)] {
            let mut hub = installed("0.0.2");
            hub.server = FakeRelease::start();
            let found = fails(&hub, releases);
            let message = found["message"].as_str().unwrap();
            let start = "Could not check for a new version: ";
            assert!(message.starts_with(start), "{message}");
            assert_eq!(found, failed(None, message, None));
        }
    }

    #[test]
    fn update_without_a_valid_bin_version_fails() {
        for version in [None, Some("not-a-version")] {
            let found = fails(&installed_as(version), None);
            let message = "bin/VERSION is missing; run the install command again.";
            assert_eq!(found, failed(None, message, None), "{version:?}");
        }
    }

    #[test]
    fn update_records_a_failed_download() {
        let hub = installed("0.0.2");
        hub.server.not_found("0.0.2", asset());
        assert_eq!(assert_failed_at(&hub, "download").len(), 1);
    }

    #[test]
    fn update_records_a_failed_verification() {
        let changed = installed("0.0.2");
        changed.server.put("0.0.2", asset(), b"other");
        assert_eq!(assert_failed_at(&changed, "verify").len(), 1);

        let of_another = installed("0.0.1");
        let other = TestSigner::from_seed([2; 32]);
        publish(
            &of_another.server,
            &other,
            "0.0.2",
            asset(),
            b"x",
            false,
            &[],
        );
        let lines = assert_failed_at(&of_another, "verify");
        assert_eq!(lines[1..], [KEY_HINT]);
    }

    #[test]
    fn an_update_that_fails_says_why() {
        type Break = fn(&Hub);
        let breaks: [(&str, Break); 2] = [
            ("download", |hub| hub.server.not_found("0.0.2", asset())),
            ("verify", |hub| hub.server.put("0.0.2", asset(), b"other")),
        ];
        for (step, breaks) in breaks {
            let hub = installed("0.0.2");
            breaks(&hub);
            let why = assert_failed_at(&hub, step).join("\n");
            let started = Started {
                first: UpdateResult::Running {
                    pid: 7,
                    started_at: hub_platform::FAKE_STARTED_AT,
                    preparing: false,
                },
                to: Version::parse("0.0.2").unwrap(),
            };
            let ended = hub.with(|ctx, _, _| wait_for_end(ctx, &started, Duration::ZERO));
            assert_eq!(ended, Err(why));
            assert!(hub.p.state().terminated.is_empty());
        }
    }

    #[test]
    fn nothing_to_update_is_said_at_once() {
        let hub = installed("0.0.1");
        let exe = paths::installed_exe(&hub.data);
        let started = hub.with(|ctx, _, releases| start_outside(ctx, 7, &exe, releases));
        assert!(matches!(started, Ok(None)));
        assert!(!file(&hub).exists());
        assert!(hub.p.state().spawned.is_empty());
        let same = Version::parse("0.0.1").unwrap();
        let said = "Alweice Hub 0.0.1 is up to date.";
        assert_eq!(nothing_newer(&same, &same), said);
    }

    #[test]
    fn update_removes_a_leftover_update_folder() {
        let hub = installed("0.0.2");
        let dir = update_dir(&hub.data);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("stale"), "left over").unwrap();
        hub.server.not_found("0.0.2", asset());
        assert_failed_at(&hub, "download");
    }

    #[test]
    fn update_records_running_first() {
        let hub = installed("0.0.2");
        let first = Cell::new(None);
        let releases = Releases {
            latest: &|| {
                first.set(Some(result(&hub)));
                Err(ReleaseError::NoLatestUrl)
            },
            ..PUBLISHED
        };
        fails(&hub, Some(&releases));
        let started_at = hub_platform::FAKE_STARTED_AT;
        assert_eq!(
            first.take(),
            Some(json!({
                "status": "running",
                "pid": std::process::id(),
                "startedAt": started_at,
            }))
        );
    }

    #[test]
    fn update_goes_on_when_the_result_file_cannot_be_written() {
        let hub = installed("0.0.1");
        let file = hub.data.join("missing").join(update_result::FILE);
        hub.with(|ctx, _, releases| {
            let record = Record::new(Some(&file), By::Command);
            let running = running(ctx, false);
            let warning = record.write_or_warning(&running).unwrap();
            let start = format!("Could not write {}: ", file.display());
            assert!(warning.starts_with(&start), "{warning}");
            assert_eq!(record.write_or_warning(&running), None);
            assert_eq!(update(ctx, &record, releases), ExitCode::SUCCESS);
        });
        assert_eq!(hub.server.requests(), ["/latest.json"]);
        assert!(!file.exists());
    }

    #[test]
    fn update_from_another_executable_is_refused() {
        let hub = installed("0.0.2");
        let exe = paths::installed_exe(&hub.data);
        let why = format!("Run the installed alweice-hub instead: {}", exe.display());
        hub.with(|ctx, _, releases| {
            let run = |file| run_with(ctx, file, Order::default(), releases, check_installed);
            assert_eq!(run(Some(&*file(&hub))), ExitCode::FAILURE);
        });
        assert_eq!(result(&hub), failed(None, &why, None));
        assert!(!hub.data.join(install_lock::LOCK_FILE).exists());
        assert!(!update_dir(&hub.data).exists());
        assert_eq!(hub.server.requests(), Vec::<String>::new());
    }

    #[test]
    fn update_without_an_install_says_so() {
        let hub = Hub::new("0.0.2");
        std::fs::remove_dir_all(&hub.data).unwrap();
        hub.with(|ctx, _, releases| {
            assert_eq!(
                check_installed(ctx),
                Err(
                    "Alweice Hub is not installed. Install it with the command in the README: \
                     https://github.com/always0537/alweice-hub#install"
                        .to_string()
                )
            );
            let run = run_with(ctx, None, Order::default(), releases, check_installed);
            assert_eq!(run, ExitCode::FAILURE);
            assert_eq!(background(ctx, Order::default()), ExitCode::FAILURE);
        });
        assert!(!hub.data.exists());
        assert_eq!(hub.server.requests(), Vec::<String>::new());
    }

    #[test]
    fn background_runs_only_from_the_installed_executable() {
        let hub = installed("0.0.2");
        std::fs::write(file(&hub), OLD_RESULT).unwrap();
        let code = hub.with(|ctx, _, _| background(ctx, Order::default()));
        assert_eq!(code, ExitCode::FAILURE);
        assert!(hub.p.state().spawned.is_empty());
        assert_eq!(std::fs::read_to_string(file(&hub)).unwrap(), OLD_RESULT);
        assert!(!hub.data.join(install_lock::LOCK_FILE).exists());
    }
}

mod recovered {
    use super::*;

    use hub_platform::FakePlatform;

    use crate::autostart;

    #[test]
    fn a_cut_off_download_is_only_cleared() {
        for (phase, is_cleared) in [(r#","phase":"preparing""#, true), ("", false)] {
            let dir = tempfile::tempdir().unwrap();
            let p = FakePlatform::new(dir.path());
            let ctx = Ctx {
                platform: &p,
                data_dir: dir.path().join("data"),
                names: autostart::names(),
                no_systemd: false,
            };
            let bin = paths::bin_dir(&ctx.data_dir);
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("VERSION"), "0.0.1\n").unwrap();
            let ready = ready_dir(&ctx.data_dir);
            std::fs::create_dir(&ready).unwrap();
            std::fs::write(ready.join("half"), "x").unwrap();
            let file = ctx.data_dir.join(update_result::FILE);
            let running = format!(r#"{{"status":"running","pid":7,"startedAt":1{phase}}}"#);
            std::fs::write(&file, running).unwrap();

            let code = recover_installed(&ctx);
            assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
            assert_eq!(ready.exists(), !is_cleared);
            let left = if is_cleared {
                Found::Missing
            } else {
                Found::Ended(interrupted("0.0.1"))
            };
            assert_eq!(update_result::read(&file), left);
            assert_eq!(p.state().terminated, Vec::<u32>::new());
        }
    }

    fn interrupted(version: &str) -> UpdateResult {
        UpdateResult::Failed(Failed {
            step: None,
            message: format!("The update was interrupted; went back to {version}."),
            log: None,
            kept: Some(version.to_string()),
            rollback_failed: false,
        })
    }

    struct Hub {
        _dir: tempfile::TempDir,
        p: FakePlatform,
        data: PathBuf,
    }

    impl Hub {
        fn new() -> Hub {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let web = paths::installed_web_dir(&data);
            std::fs::create_dir_all(&web).unwrap();
            std::fs::write(web.join("index.html"), "web").unwrap();
            let exe = paths::installed_exe(&data);
            std::fs::write(&exe, "installed").unwrap();
            for sidecar in version::sidecar_names(&exe).iter().take(1) {
                std::fs::write(sidecar, "0.0.1").unwrap();
            }
            std::fs::write(paths::bin_dir(&data).join("VERSION"), "0.0.1\n").unwrap();
            let p = FakePlatform::new(dir.path());
            Hub { _dir: dir, p, data }
        }

        fn file(&self) -> PathBuf {
            self.data.join(update_result::FILE)
        }

        fn recover(&self) -> ExitCode {
            recover_installed(&Ctx {
                platform: &self.p,
                data_dir: self.data.clone(),
                names: autostart::names(),
                no_systemd: false,
            })
        }

        fn bin(&self) -> Vec<(PathBuf, Option<Vec<u8>>)> {
            let mut files: Vec<_> = std::fs::read_dir(paths::bin_dir(&self.data))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .map(|path| (path.clone(), std::fs::read(path).ok()))
                .collect();
            files.sort();
            files
        }
    }

    #[test]
    fn recover_with_nothing_to_do_writes_nothing() {
        let hub = Hub::new();
        let before = hub.bin();
        assert_eq!(hub.recover(), ExitCode::SUCCESS);
        assert!(!hub.file().exists());
        assert_eq!(hub.bin(), before);
    }

    #[test]
    fn recover_leaves_a_live_update_alone() {
        let hub = Hub::new();
        let started_at = hub_platform::FAKE_STARTED_AT;
        let running = format!(r#"{{"status":"running","pid":7,"startedAt":{started_at}}}"#);
        std::fs::write(hub.file(), &running).unwrap();
        assert_eq!(hub.recover(), ExitCode::SUCCESS);
        assert_eq!(std::fs::read_to_string(hub.file()).unwrap(), running);
    }

    #[test]
    fn recover_puts_back_a_swap_cut_off_before_the_executable() {
        for can_delete_running_exe in [true, false] {
            let hub = Hub::new();
            hub.p.state().can_delete_running_exe = can_delete_running_exe;
            let before = hub.bin();
            let exe = paths::installed_exe(&hub.data);
            let moved = [paths::bin_dir(&hub.data).join("VERSION")];
            for path in moved
                .into_iter()
                .chain(version::sidecar_names(&exe).into_iter().take(1))
            {
                std::fs::rename(&path, install::old_of(&path)).unwrap();
            }
            std::fs::write(hub.file(), r#"{"status":"running","pid":7,"startedAt":1}"#).unwrap();

            assert_eq!(hub.recover(), ExitCode::SUCCESS);
            assert_eq!(
                update_result::read(&hub.file()),
                Found::Ended(interrupted("0.0.1"))
            );
            assert_eq!(hub.bin(), before);
            assert_eq!(install::olds(&hub.data), Vec::<PathBuf>::new());
            assert!(hub.p.state().spawned.is_empty());
        }
    }

    #[test]
    fn put_back_or_cut_off_before_the_swap() {
        for outcome in [Recovered::PutBack, Recovered::Nothing] {
            for ended in [false, true] {
                assert_eq!(
                    recovered_result(Ok(outcome), ended, Some("0.0.1"), Some("0.0.1")),
                    (Some(interrupted("0.0.1")), true)
                );
            }
        }
        assert_eq!(
            recovered_result(Ok(Recovered::PutBack), false, None, None),
            (
                Some(UpdateResult::Failed(Failed::plain(
                    "The update was interrupted; went back to the previous version."
                ))),
                true
            )
        );
    }

    #[test]
    fn a_finished_swap_is_done_unless_the_file_says_how_it_ended() {
        assert_eq!(
            recovered_result(Ok(Recovered::Finished), false, Some("0.0.2"), Some("0.0.1")),
            (
                Some(UpdateResult::Done {
                    from: None,
                    to: "0.0.2".to_string()
                }),
                true
            )
        );
        assert_eq!(
            recovered_result(Ok(Recovered::Finished), true, Some("0.0.2"), Some("0.0.1")),
            (None, true)
        );
    }

    #[test]
    fn a_failed_rollback_asks_for_a_repair() {
        for (old, shown) in [(Some("0.0.1"), "0.0.1"), (None, "the previous version")] {
            assert_eq!(
                recovered_result(Err(()), false, Some("0.0.2"), old),
                (
                    Some(UpdateResult::Failed(Failed {
                        step: None,
                        message: format!(
                            "Could not go back to {shown}; run the install command again to repair."
                        ),
                        log: None,
                        kept: None,
                        rollback_failed: true,
                    })),
                    false
                )
            );
        }
    }
}

mod settled {
    use super::*;

    #[test]
    fn a_result_being_replaced_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(update_result::FILE);
        std::fs::write(&file, "half").unwrap();
        let done = UpdateResult::Done {
            from: None,
            to: "0.0.2".to_string(),
        };
        let writer = {
            let (file, done) = (file.clone(), done.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                update_result::write(&file, By::Command, &done).unwrap();
            })
        };
        let found = read_settled(&file, Duration::from_secs(10));
        writer.join().unwrap();
        assert_eq!(found, Found::Ended(done));
    }

    #[test]
    fn a_result_that_stays_away_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(update_result::FILE);
        assert_eq!(
            read_settled(&file, Duration::from_millis(1)),
            Found::Missing
        );
    }
}

mod taken {
    use super::*;

    use hub_platform::FakePlatform;

    use crate::autostart;

    const UPDATER: u32 = 4321;
    const AT_ONCE: Duration = Duration::from_millis(1);

    struct Case {
        dir: tempfile::TempDir,
        platform: FakePlatform,
    }

    impl Case {
        fn new(installed: &str, updater_lives: bool) -> Case {
            let dir = tempfile::tempdir().unwrap();
            let bin = paths::bin_dir(dir.path());
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("VERSION"), format!("{installed}\n")).unwrap();
            let platform = FakePlatform::new("/h");
            platform.state().alive = Some(updater_lives.then_some(UPDATER).into_iter().collect());
            Case { dir, platform }
        }

        fn file(&self) -> PathBuf {
            self.dir.path().join(update_result::FILE)
        }

        fn running(&self) -> UpdateResult {
            UpdateResult::Running {
                pid: UPDATER,
                started_at: self.platform.state().started_at,
                preparing: false,
            }
        }

        fn wait(&self, settle: Duration) -> Result<(), String> {
            let ctx = Ctx {
                platform: &self.platform,
                data_dir: self.dir.path().to_path_buf(),
                names: autostart::names(),
                no_systemd: false,
            };
            let started = Started {
                first: self.running(),
                to: Version::parse("0.0.2").unwrap(),
            };
            wait_for_end(&ctx, &started, settle)
        }
    }

    fn without_result() -> Result<(), String> {
        Err("The update ended without a result.".to_string())
    }

    #[test]
    fn a_taken_result_with_the_new_version_installed_is_done() {
        assert_eq!(Case::new("0.0.2", false).wait(AT_ONCE), Ok(()));
    }

    #[test]
    fn a_taken_result_with_the_old_version_installed_is_no_result() {
        assert_eq!(Case::new("0.0.1", false).wait(AT_ONCE), without_result());
    }

    #[test]
    fn a_missing_result_of_a_live_update_is_not_done() {
        assert_eq!(Case::new("0.0.2", true).wait(AT_ONCE), without_result());
    }

    #[test]
    fn a_live_update_is_waited_for_though_the_new_version_is_installed() {
        let case = Case::new("0.0.2", true);
        let file = case.file();
        update_result::write(&file, By::Command, &case.running()).unwrap();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let failed = UpdateResult::Failed(Failed::plain("Kept 0.0.1."));
            update_result::write(&file, By::Command, &failed).unwrap();
        });
        let ended = case.wait(Duration::from_secs(10));
        writer.join().unwrap();
        assert_eq!(ended, Err("Kept 0.0.1.".to_string()));
    }
}
