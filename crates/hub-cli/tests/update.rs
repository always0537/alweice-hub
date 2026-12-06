//! Checking npm for a newer version: the core's schedule, `status` and `_update-check`. The
//! registry is a fake on 127.0.0.1 (HUB_TEST_NPM_URL).
#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use hub_platform::Platform;

use common::{Hub, Reply, fake_registry, first_line, update_json, wait_until};

#[test]
fn run_checks_within_35_seconds() {
    let hub = Hub::checking();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let mut child = hub.spawn(
        None,
        &["run", "--port", &hub.port_str()],
        &[("HUB_TEST_NPM_URL", &url)],
    );
    assert!(first_line(&mut child).contains("Alweice Hub"));
    let found = wait_until(Duration::from_secs(35), || {
        update_json(&hub.data_dir)["latest"] == "9.9.9"
    });
    assert!(
        found,
        "update.json: {}\nlog: {}",
        update_json(&hub.data_dir),
        hub.log()
    );
}

#[test]
fn run_with_checks_off_never_checks() {
    let hub = Hub::new();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let mut child = hub.spawn(
        None,
        &["run", "--port", &hub.port_str()],
        &[("HUB_TEST_NPM_URL", &url)],
    );
    assert!(first_line(&mut child).contains("Alweice Hub"));
    std::thread::sleep(Duration::from_secs(35));
    assert!(
        update_json(&hub.data_dir).get("attemptedAt").is_none(),
        "{}",
        update_json(&hub.data_dir)
    );
    assert!(!hub.log().contains("update check:"), "{}", hub.log());
}

const UPDATE_LINE: &str = "Update:    9.9.9 is available. Run npm i -g @alweice0537/alweice-hub@latest, then alweice-hub restart";

fn write_latest(hub: &Hub, latest: &str) {
    std::fs::write(
        hub.data_dir.join("update.json"),
        format!(
            r#"{{"attemptedAt":"{}","latest":"{latest}"}}"#,
            hub_core::time::now()
        ),
    )
    .unwrap();
}

fn status_text(hub: &Hub, extra_env: &[(&str, &str)]) -> std::process::Output {
    hub.cmd_env(None, &["status", "--port", &hub.port_str()], extra_env)
}

fn started_lines(hub: &Hub) -> usize {
    hub.log()
        .lines()
        .filter(|l| l.contains("update check: started"))
        .count()
}

/// The pid `_update-check` wrote; tracked so the hub kills it if the test fails first.
fn wait_pid(hub: &Hub, pid_file: &std::path::Path, limit: Duration) -> Option<u32> {
    let mut pid = None;
    wait_until(limit, || {
        pid = std::fs::read_to_string(pid_file)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        pid.is_some()
    });
    if let Some(pid) = pid {
        hub.track(pid);
    }
    pid
}

#[test]
fn status_shows_a_newer_version_before_at_login() {
    let hub = Hub::new();
    write_latest(&hub, "9.9.9");
    let out = status_text(&hub, &[]);
    assert_eq!(out.status.code(), Some(0));
    let text = common::stdout(&out);
    let update = text.find(UPDATE_LINE).unwrap_or_else(|| panic!("{text}"));
    let running = text.find("\nRunning:").unwrap();
    let at_login = text.find("\nAt login:").unwrap();
    assert!(running < update && update < at_login, "{text}");

    let json = hub.status_json();
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "api",
            "autostart",
            "dataDir",
            "launcher",
            "linger",
            "log",
            "manager",
            "port",
            "state",
            "version"
        ]
    );
}

#[test]
fn status_is_quiet_about_the_same_or_older_version() {
    let hub = Hub::new();
    for latest in [hub_core::VERSION, "0.1.0", "garbage"] {
        write_latest(&hub, latest);
        let text = common::stdout(&status_text(&hub, &[]));
        assert!(!text.contains("Update:"), "{latest}: {text}");
    }
}

#[test]
fn status_starts_one_background_check_that_ends() {
    let hub = Hub::checking();
    let url = fake_registry(Reply::Hang);
    let pid_file = hub.root().join("check.pid");
    let pid_path = pid_file.to_string_lossy().into_owned();
    let env = [
        ("HUB_TEST_NPM_URL", url.as_str()),
        ("HUB_TEST_PID_FILE", pid_path.as_str()),
    ];
    let started = Instant::now();
    let out = status_text(&hub, &env);
    let took = started.elapsed();
    let ended = Instant::now();
    println!("status took {took:?}");
    assert_eq!(out.status.code(), Some(0));
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(common::stderr(&out), "");
    // A second status right away finds the attempt already recorded.
    let again = status_text(&hub, &env);
    assert_eq!(again.status.code(), Some(0));

    let pid = wait_pid(&hub, &pid_file, Duration::from_secs(5)).expect("no pid file");
    assert!(wait_until(Duration::from_secs(5), || started_lines(&hub) >= 1));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(started_lines(&hub), 1, "{}", hub.log());

    let platform = Platform::native();
    let gone = wait_until(
        Duration::from_secs(22).saturating_sub(ended.elapsed()),
        || !platform.processes.is_alive(pid),
    );
    println!("_update-check ended {:?} after status", ended.elapsed());
    assert!(gone, "pid {pid} still runs");
}

#[test]
fn status_with_checks_off_records_nothing() {
    let hub = Hub::new();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let out = status_text(&hub, &[("HUB_TEST_NPM_URL", &url)]);
    assert_eq!(out.status.code(), Some(0));
    std::thread::sleep(Duration::from_secs(5));
    assert!(
        update_json(&hub.data_dir).get("attemptedAt").is_none(),
        "{}",
        update_json(&hub.data_dir)
    );
    assert!(!hub.log().contains("update check:"), "{}", hub.log());
}

#[test]
fn status_then_status_shows_what_the_background_check_found() {
    let hub = Hub::checking();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let pid_file = hub.root().join("check.pid");
    let pid_path = pid_file.to_string_lossy().into_owned();
    let env = [
        ("HUB_TEST_NPM_URL", url.as_str()),
        ("HUB_TEST_PID_FILE", pid_path.as_str()),
    ];
    let first = common::stdout(&status_text(&hub, &env));
    assert!(!first.contains("Update:"), "{first}");
    let pid = wait_pid(&hub, &pid_file, Duration::from_secs(5)).expect("no pid file");
    assert!(wait_until(Duration::from_secs(10), || {
        update_json(&hub.data_dir)["latest"] == "9.9.9"
    }));
    let second = common::stdout(&status_text(&hub, &env));
    assert!(second.contains(UPDATE_LINE), "{second}");
    let platform = Platform::native();
    assert!(wait_until(Duration::from_secs(22), || !platform
        .processes
        .is_alive(pid)));
}

#[test]
fn update_check_alone_ends_within_20_seconds() {
    let hub = Hub::checking();
    let url = fake_registry(Reply::Hang);
    let started = Instant::now();
    let out = hub.cmd_env(None, &["_update-check"], &[("HUB_TEST_NPM_URL", &url)]);
    let took = started.elapsed();
    println!("_update-check took {took:?}");
    assert_eq!(out.status.code(), Some(0));
    assert!(took < Duration::from_secs(22), "{took:?}");
    assert!(hub.log().contains("update check: npm: "), "{}", hub.log());
}

#[test]
fn update_check_with_checks_off_does_nothing() {
    let hub = Hub::new();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let out = hub.cmd_env(None, &["_update-check"], &[("HUB_TEST_NPM_URL", &url)]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(update_json(&hub.data_dir), serde_json::Value::Null);
}

#[test]
fn update_check_is_refused_next_to_the_desktop_app() {
    let hub = Hub::checking();
    let app = hub.root().join("Alweice Hub.exe");
    std::fs::write(&app, b"").unwrap();
    common::write_desktop_json(&hub.data_dir, &app);
    let out = hub.cmd(None, &["_update-check"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(update_json(&hub.data_dir).get("attemptedAt"), None);
}
