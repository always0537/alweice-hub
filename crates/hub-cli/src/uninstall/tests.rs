use super::*;
use hub_platform::FakePlatform;

#[test]
fn cleanup_removes_earlier_copies_first() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some(Default::default());
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("bin")).unwrap();
    let old = data.join("bin").join("alweice-hub.exe.old");
    std::fs::write(&old, "x").unwrap();

    let held = install_lock::acquire(&data).unwrap();
    assert_eq!(cleanup(&p, 1, old.clone()), ExitCode::FAILURE);
    assert_eq!(p.state().cleanup_copies_removed, 1);
    assert!(old.exists());

    drop(held);
    assert_eq!(cleanup(&p, 1, old.clone()), ExitCode::SUCCESS);
    assert_eq!(p.state().cleanup_copies_removed, 2);
    assert!(!old.exists());
}

#[test]
fn cleanup_waits_for_the_process_then_deletes() {
    const PID: u32 = 7;
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some([PID].into());
    let target = dir.path().join("gone");
    std::fs::create_dir_all(target.join("sub")).unwrap();
    std::fs::write(target.join("sub").join("f"), "x").unwrap();
    let process = {
        let (p, target) = (p.clone(), target.clone());
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while p.state().alive_asked < 3 {
                assert!(Instant::now() < deadline, "it did not wait");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(target.exists(), "deleted before the process ended");
            p.state().alive = Some(Default::default());
        })
    };
    assert_eq!(cleanup(&p, PID, target.clone()), ExitCode::SUCCESS);
    process.join().unwrap();
    assert!(!target.exists());
}

#[test]
fn cleanup_does_not_delete_under_a_running_install() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some(Default::default());
    let data = dir.path().join("data");
    let bin = paths::bin_dir(&data);
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("new"), "x").unwrap();

    let held = install_lock::acquire(&data).unwrap();
    assert_eq!(cleanup(&p, 1, bin.clone()), ExitCode::FAILURE);
    assert!(bin.join("new").exists());

    drop(held);
    assert_eq!(cleanup(&p, 1, bin.clone()), ExitCode::SUCCESS);
    assert!(!bin.exists());
    assert!(data.join(install_lock::LOCK_FILE).exists());
}

#[test]
fn uninstall_removes_nothing_when_the_core_does_not_stop() {
    const PID: u32 = 77;
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().has_run_values = true;
    let ctx = Ctx {
        platform: &p,
        data_dir: dir.path().join("data"),
        names: autostart::names(),
        no_systemd: false,
    };
    let bin = paths::bin_dir(&ctx.data_dir);
    let exe = paths::installed_exe(&ctx.data_dir);
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(&exe, "x").unwrap();
    p.state().user_path = vec![bin.clone()];
    let login_start = (ctx.names.run_value.clone(), "serve".to_string());
    p.state().run_values = [login_start].into();
    let answers = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let core = serde_json::json!({
        "pid": PID,
        "port": answers.local_addr().unwrap().port(),
        "startedAt": hub_platform::FAKE_STARTED_AT + 5_000,
    });
    std::fs::write(ctx.data_dir.join("core.json"), core.to_string()).unwrap();

    for purge in [false, true] {
        let failure = steps(&ctx, purge).unwrap_err();
        assert_eq!(
            failure_text(&ctx, &failure),
            format!(
                "Uninstall stopped: Alweice Hub is still running (pid {PID}). Nothing was removed. Log: {}",
                paths::log_file(&ctx.data_dir).display()
            )
        );
        assert_eq!(run(&ctx, purge), ExitCode::FAILURE);
        assert!(exe.is_file());
        assert_eq!(p.state().user_path, std::slice::from_ref(&bin));
        assert_eq!(p.state().run_values.len(), 1);
        assert!(p.state().terminated.is_empty());
    }
}
