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

    struct Hub {
        _dir: tempfile::TempDir,
        p: FakePlatform,
        data: PathBuf,
        server: FakeRelease,
        signer: TestSigner,
    }

    fn asset() -> &'static str {
        hub_platform::release_asset_name().unwrap()
    }

    impl Hub {
        fn new(published: &str) -> Hub {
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

        fn with<T>(&self, run: impl FnOnce(&Ctx, &Record, &Releases) -> T) -> T {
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
