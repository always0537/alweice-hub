use super::*;
use hub_platform::FakePlatform;

fn ctx(p: &FakePlatform, dir: &Path) -> Ctx<'static> {
    // The fake lives as long as the test; leaking it keeps the signatures simple.
    let p: &'static FakePlatform = Box::leak(Box::new(p.clone()));
    Ctx {
        platform: p,
        data_dir: dir.to_path_buf(),
        names: names(),
        no_systemd: false,
    }
}

fn install(dir: &Path) {
    let exe = paths::installed_exe(dir);
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(exe, b"").unwrap();
}

#[cfg(feature = "test-hooks")]
#[test]
fn test_builds_never_use_the_product_names() {
    let n = names();
    assert_ne!(n.run_value, "AlweiceHub");
    assert_ne!(n.service, "alweice-hub");
    assert!(n.run_value.starts_with("AlweiceHubTest"), "{n:?}");
    assert!(n.service.starts_with("alweice-hub-test"), "{n:?}");
    assert_ne!(n.path_value, "Path");
    assert!(n.path_value.starts_with("AlweiceHubTestPath"), "{n:?}");
}

#[test]
fn run_value_command_names_the_folder() {
    let dir = Path::new("/data dir");
    let exe = paths::installed_exe(dir);
    assert_eq!(
        run_value_command(dir),
        format!(
            "\"{}\" serve --data-dir \"{}\"",
            exe.display(),
            dir.display()
        )
    );
    assert!(!run_value_command(dir).contains("--port"));
}

#[test]
fn unit_file() {
    let dir = Path::new("/home/u/100% data");
    let text = unit_contents(dir);
    let exe = systemd_quote_exec(&paths::installed_exe(dir).to_string_lossy());
    assert!(
        text.contains(&format!(
            "ExecStart={exe} serve --data-dir \"/home/u/100%% data\"\n"
        )),
        "{text}"
    );
    for line in [
        "[Unit]\nDescription=Alweice Hub\n",
        "Restart=on-failure\n",
        "RestartPreventExitStatus=3\n",
        "TimeoutStopSec=5\n",
        "StandardOutput=null\n",
        "StandardError=null\n",
        "[Install]\nWantedBy=default.target\n",
    ] {
        assert!(text.contains(line), "{line:?} in {text}");
    }
}

#[test]
fn which_mechanism() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let mut c = ctx(&p, dir.path());
    assert_eq!(c.mechanism(), Mechanism::UserService);
    c.no_systemd = true;
    assert_eq!(c.mechanism(), Mechanism::None);
    c.no_systemd = false;
    p.state().user_services = false;
    assert_eq!(c.mechanism(), Mechanism::None);
    p.state().has_run_values = true;
    assert_eq!(c.mechanism(), Mechanism::RunValue);
}

#[test]
fn register_needs_the_installed_executable() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let err = register(&c).unwrap_err();
    assert_eq!(
        err,
        format!(
            "Install Alweice Hub first: {} does not exist.",
            paths::installed_exe(dir.path()).display()
        )
    );
    assert!(p.state().units.is_empty());
}

#[test]
fn run_value_on_off_and_task_manager() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    let p = FakePlatform::new(dir.path());
    p.state().has_run_values = true;
    let c = ctx(&p, dir.path());
    assert_eq!(state(&c), LoginState::Off);
    assert_eq!(register(&c).unwrap(), None);
    assert_eq!(
        p.state().run_values.get(&c.names.run_value),
        Some(&run_value_command(dir.path()))
    );
    assert_eq!(state(&c), LoginState::On);
    p.state()
        .disabled_in_task_manager
        .insert(c.names.run_value.clone());
    assert_eq!(state(&c), LoginState::DisabledInTaskManager);
    // Turning it on again also clears "disabled" in Task Manager.
    register(&c).unwrap();
    assert_eq!(state(&c), LoginState::On);
    assert!(p.state().disabled_in_task_manager.is_empty());
    unregister(&c).unwrap();
    assert_eq!(state(&c), LoginState::Off);
    // Not there any more: still fine.
    unregister(&c).unwrap();
}

#[test]
fn a_run_value_for_another_folder_is_not_ours() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().has_run_values = true;
    let c = ctx(&p, dir.path());
    p.state().run_values.insert(
        c.names.run_value.clone(),
        "\"C:\\elsewhere\\bin\\alweice-hub.exe\" serve".to_string(),
    );
    assert_eq!(state(&c), LoginState::Off);
}

#[test]
fn user_service_with_linger() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    assert_eq!(state(&c), LoginState::Off);
    assert_eq!(linger(&c), Some(false));
    assert_eq!(register(&c).unwrap(), None);
    assert_eq!(
        p.state().units.get(&c.names.service),
        Some(&unit_contents(dir.path()))
    );
    assert_eq!(state(&c), LoginState::On);
    assert_eq!(linger(&c), Some(true));
    assert!(c.service_managed());
    unregister(&c).unwrap();
    assert_eq!(state(&c), LoginState::Off);
    // Turning it off leaves linger alone, and the unit file stays.
    assert_eq!(linger(&c), Some(true));
    assert!(c.service_managed());
}

#[test]
fn an_existing_unit_is_not_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    p.state()
        .units
        .insert(c.names.service.clone(), "mine".to_string());
    register(&c).unwrap();
    assert_eq!(
        p.state().units.get(&c.names.service).map(String::as_str),
        Some("mine")
    );
}

#[test]
fn linger_refused_is_a_note_not_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    let p = FakePlatform::new(dir.path());
    p.state().linger_allowed = false;
    let c = ctx(&p, dir.path());
    let note = register(&c).unwrap().unwrap();
    assert_eq!(
        note,
        "Could not turn on linger: Alweice Hub starts when you log in and stops when you log out. \
         To keep it running, run: sudo loginctl enable-linger tester"
    );
    assert_eq!(state(&c), LoginState::On);
    assert_eq!(
        linger_off_line(&c).unwrap(),
        "Linger is off: it starts when you log in and stops when you log out. Run: sudo \
         loginctl enable-linger tester"
    );
}

#[test]
fn no_systemd() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path());
    let p = FakePlatform::new(dir.path());
    p.state().user_services = false;
    let c = ctx(&p, dir.path());
    assert_eq!(state(&c), LoginState::NotAvailable);
    assert_eq!(linger(&c), None);
    assert_eq!(
        register(&c).unwrap_err(),
        "This machine has no systemd user service; Alweice Hub will not start automatically."
    );
    unregister(&c).unwrap();
    assert!(!c.service_managed());
}

#[test]
fn linger_without_a_user_manager_asks_loginctl() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().user_services = false;
    // The linger file says nothing here: only loginctl is asked.
    p.state().linger.insert("tester".to_string());
    let c = ctx(&p, dir.path());
    for answer in [Some(true), Some(false), None] {
        p.state().linger_without_bus = answer;
        assert_eq!(linger(&c), answer);
    }
    // With a user manager the linger file decides, whatever loginctl would say.
    p.state().user_services = true;
    p.state().linger_without_bus = Some(false);
    assert_eq!(linger(&c), Some(true));
}

#[test]
fn linger_on_windows_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().has_run_values = true;
    p.state().linger_without_bus = Some(true);
    p.state().linger.insert("tester".to_string());
    let c = ctx(&p, dir.path());
    assert_eq!(linger(&c), None);
}

#[test]
fn a_dollar_in_the_folder_is_refused_for_systemd() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("a$b");
    install(&data);
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, &data);
    assert_eq!(
        register(&c).unwrap_err(),
        "The data folder path contains \"$\", which systemd cannot run reliably. Use a folder \
         without \"$\"."
    );
    assert!(p.state().units.is_empty());
}

#[test]
fn disabling_without_a_unit_is_fine() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    unregister(&c).unwrap();
}

#[test]
fn trailing_backslashes_are_doubled_before_the_closing_quote() {
    assert_eq!(quoted(r"C:\data"), r#""C:\data""#);
    assert_eq!(quoted(r"E:\"), r#""E:\\""#);
    assert_eq!(quoted(r"E:\a\\"), r#""E:\a\\\\""#);
}

#[test]
fn turning_off_without_reaching_an_existing_unit_fails() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    p.state()
        .units
        .insert(c.names.service.clone(), "x".to_string());
    p.state().enabled_units.insert(c.names.service.clone());
    // This session cannot reach the user manager.
    p.state().user_services = false;
    assert_eq!(
        unregister(&c).unwrap_err(),
        p.user_services_unreachable_message()
    );
}
