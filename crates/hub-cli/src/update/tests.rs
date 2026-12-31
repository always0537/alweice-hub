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
            let result = start_in_background(&ctx, &installed, SHORT);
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
        let result = start_in_background(&ctx, &installed, Duration::from_secs(10));
        assert!(started.elapsed() < Duration::from_secs(5));
        let message = result.unwrap_err();
        assert!(message.contains("systemd-run"), "{message}");
    }

    fn write_when_started(p: &FakePlatform, file: PathBuf, text: &'static str) {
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
            start_in_background(&ctx, &installed, Duration::from_secs(10)),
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
            start_in_background(&ctx, &installed, Duration::from_secs(10)),
            Ok(r#"{"status":"failed","step":null,"message":"Unreadable update result.","log":null,"kept":null,"rollbackFailed":false}"#.to_string())
        );
    }
}

mod recovered {
    use super::*;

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
                update_result::write(&file, &done).unwrap();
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
        update_result::write(&file, &case.running()).unwrap();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let failed = UpdateResult::Failed(Failed::plain("Kept 0.0.1."));
            update_result::write(&file, &failed).unwrap();
        });
        let ended = case.wait(Duration::from_secs(10));
        writer.join().unwrap();
        assert_eq!(ended, Err("Kept 0.0.1.".to_string()));
    }
}
