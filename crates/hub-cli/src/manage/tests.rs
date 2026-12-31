use super::*;
use crate::autostart::Ctx;
use hub_platform::FakePlatform;
use std::path::Path;

fn ctx(p: &FakePlatform, dir: &Path) -> Ctx<'static> {
    let p: &'static FakePlatform = Box::leak(Box::new(p.clone()));
    Ctx {
        platform: p,
        data_dir: dir.to_path_buf(),
        names: autostart::names(),
        no_systemd: false,
    }
}

fn status(login: LoginState, setting: bool, linger: Option<bool>) -> Status {
    Status {
        version: "0.3.0".to_string(),
        running: None,
        port: 7800,
        setting,
        login,
        linger,
        web: (false, None),
        new_version: None,
        hub_id: None,
        bound_to_session: false,
    }
}

#[test]
fn status_text_with_a_new_version() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let mut s = status(LoginState::Off, false, Some(true));
    s.new_version = Some("0.4.0".to_string());
    assert_eq!(
        status_text(&c, &s),
        "Version: 0.3.0\nRunning: no\nPort: 7800\nStarts at login: off\nWeb app: not installed\n\
         New version 0.4.0 is available. Run: alweice-hub update\n"
    );
}

#[test]
fn status_text_running_with_web_app() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let mut s = status(LoginState::On, true, None);
    s.running = Some(HubInfo {
        api: 1,
        version: "0.3.1".to_string(),
        pid: 1234,
    });
    s.web = (true, Some("0.3.0".to_string()));
    assert_eq!(
        status_text(&c, &s),
        "Version: 0.3.0\nRunning: yes, pid 1234, version 0.3.1\nPort: 7800\nStarts at login: on\nWeb app: installed 0.3.0\n"
    );
    s.web = (true, None);
    assert!(status_text(&c, &s).ends_with("Web app: installed\n"));
}

#[test]
fn the_four_login_states() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    for (login, line) in [
        (LoginState::On, "Starts at login: on\n"),
        (LoginState::Off, "Starts at login: off\n"),
        (
            LoginState::DisabledInTaskManager,
            "Starts at login: off (disabled in Task Manager)\n",
        ),
        (
            LoginState::NotAvailable,
            "Starts at login: not available on this machine\n",
        ),
    ] {
        let text = status_text(&c, &status(login, login.is_on(), None));
        assert!(text.contains(line), "{text}");
    }
}

#[test]
fn a_setting_that_differs_from_the_system_says_how_to_fix_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let text = status_text(&c, &status(LoginState::Off, true, None));
    assert!(
        text.contains(
            "Starts at login: off\n  The setting says on, but login start is off. Run: alweice-hub config set autostart on\n"
        ),
        "{text}"
    );
    let text = status_text(&c, &status(LoginState::DisabledInTaskManager, true, None));
    assert!(
        text.contains("The setting says on, but login start is off."),
        "{text}"
    );
    let text = status_text(&c, &status(LoginState::On, false, None));
    assert!(
        text.contains("Run: alweice-hub config set autostart off\n"),
        "{text}"
    );
    let text = status_text(&c, &status(LoginState::NotAvailable, true, None));
    assert!(!text.contains("The setting says"), "{text}");
}

#[test]
fn linger_off_adds_the_sudo_line() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let text = status_text(&c, &status(LoginState::On, true, Some(false)));
    assert!(
        text.contains(
            "Starts at login: on\nLinger is off: it starts when you log in and stops when you log out. Run: sudo loginctl enable-linger tester\n"
        ),
        "{text}"
    );
    assert!(!status_text(&c, &status(LoginState::On, true, Some(true))).contains("Linger"));
    assert!(!status_text(&c, &status(LoginState::Off, false, Some(false))).contains("Linger"));
}

#[test]
fn json_fields() {
    let mut s = status(LoginState::On, true, None);
    assert_eq!(
        status_json(&s),
        serde_json::json!({
            "version": "0.3.0", "api": hub_client::API_VERSION, "running": false, "pid": null,
            "runningVersion": null, "port": 7800, "autostart": true, "linger": null,
            "webInstalled": false, "hubId": null, "boundToSession": false
        })
    );
    s.running = Some(HubInfo {
        api: 1,
        version: "0.3.0".to_string(),
        pid: 9,
    });
    s.linger = Some(false);
    s.login = LoginState::DisabledInTaskManager;
    s.hub_id = Some("01JF3Q8V7N2M4K5P6R7S8T9V0W".to_string());
    let v = status_json(&s);
    assert_eq!(v["hubId"], "01JF3Q8V7N2M4K5P6R7S8T9V0W");
    assert_eq!(v["boundToSession"], false);
    s.bound_to_session = true;
    assert_eq!(status_json(&s)["boundToSession"], true);
    assert_eq!(v["running"], true);
    assert_eq!(v["pid"], 9);
    assert_eq!(v["runningVersion"], "0.3.0");
    assert_eq!(v["linger"], false);
    assert_eq!(v["autostart"], false);
    s.new_version = Some("0.4.0".to_string());
    let mut keys: Vec<String> = status_json(&s)
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    keys.sort();
    let mut want = [
        "version",
        "api",
        "running",
        "pid",
        "runningVersion",
        "port",
        "autostart",
        "linger",
        "webInstalled",
        "hubId",
        "boundToSession",
    ];
    want.sort();
    assert_eq!(keys, want);
}

fn write_core_json(dir: &Path, pid: u32, started_at: Option<u64>) {
    let mut v = serde_json::json!({"pid": pid, "port": 1});
    if let Some(t) = started_at {
        v["startedAt"] = t.into();
    }
    std::fs::write(dir.join("core.json"), v.to_string()).unwrap();
}

#[test]
fn stop_without_core_json_or_with_a_dead_pid_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    assert_eq!(stop_core(&c), StopResult::NotRunning);
    write_core_json(dir.path(), 77, Some(5));
    p.state().alive = Some(Default::default());
    assert_eq!(stop_core(&c), StopResult::NotRunning);
}

#[test]
fn stop_refuses_an_old_core_json() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    write_core_json(dir.path(), 77, None);
    assert_eq!(stop_core(&c), StopResult::OldCore);
    assert!(p.state().terminated.is_empty());
}

#[test]
fn a_reused_pid_is_not_ours_and_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    write_core_json(dir.path(), 77, Some(hub_platform::FAKE_STARTED_AT + 5_000));
    assert_eq!(recorded(&c), Recorded::Stale);
    assert_eq!(stop_core(&c), StopResult::Stale);
    assert!(p.state().terminated.is_empty());
    assert!(!dir.path().join("core.json").exists());
    assert_eq!(stop_core(&c), StopResult::NotRunning);
}

#[test]
fn a_reused_pid_is_left_alone_while_its_port_answers() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().user_services = false;
    let c = ctx(&p, dir.path());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let core = serde_json::json!({
        "pid": 77,
        "port": listener.local_addr().unwrap().port(),
        "startedAt": hub_platform::FAKE_STARTED_AT + 5_000,
    });
    std::fs::write(dir.path().join("core.json"), core.to_string()).unwrap();
    assert_eq!(stop_core(&c), StopResult::Failed(77));
    assert!(p.state().terminated.is_empty());
    assert!(dir.path().join("core.json").exists());
}

#[test]
fn r2_creation_time_within_a_second() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let core = |t: u64| CoreFile {
        pid: 77,
        port: 1,
        started_at: Some(t),
        hub_id: None,
        bound_to_session: false,
    };
    let t = hub_platform::FAKE_STARTED_AT;
    assert!(may_terminate(&c, &core(t + 999), t + 999));
    assert!(may_terminate(&c, &core(t - 1000), t - 1000));
    assert!(!may_terminate(&c, &core(t + 1001), t + 1001));
    p.state().alive = Some(Default::default());
    assert!(!may_terminate(&c, &core(t), t));
}

#[test]
fn a_stuck_core_is_ended_after_the_checks() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some([77].into());
    p.state().user_services = false;
    let c = ctx(&p, dir.path());
    write_core_json(dir.path(), 77, Some(hub_platform::FAKE_STARTED_AT));
    assert_eq!(stop_core(&c), StopResult::Stopped);
    assert_eq!(p.state().terminated, vec![77]);
}

#[test]
fn a_service_managed_core_is_stopped_through_systemd() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some([77].into());
    let c = ctx(&p, dir.path());
    p.state()
        .units
        .insert(c.names.service.clone(), "x".to_string());
    write_core_json(dir.path(), 77, Some(hub_platform::FAKE_STARTED_AT));
    assert_eq!(stop_core(&c), StopResult::Failed(77));
    assert_eq!(p.state().stopped_units, vec![c.names.service.clone()]);
    assert!(p.state().terminated.is_empty());
}
