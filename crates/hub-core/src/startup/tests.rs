use super::*;
use crate::clock::SystemClock;
use hub_platform::{FAKE_STARTED_AT, FakePlatform};

fn opts(dir: &Path) -> ServeOptions {
    ServeOptions {
        data_dir: dir.join("data"),
        port: Some(0),
        web_dir: dir.join("web"),
        home: Some(dir.join("home")),
        search_path: None,
        hooks: TestHooks::default(),
    }
}

fn record(pid: u32, port: u16, started_at: Option<u64>) -> CoreFile {
    CoreFile {
        pid,
        port,
        started_at,
    }
}

#[test]
fn secrets_are_32_random_bytes() {
    let a = random_secret();
    assert_eq!(URL_SAFE_NO_PAD.decode(&a).unwrap().len(), 32);
    assert_ne!(a, random_secret());
}

#[test]
fn core_file_reading() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_core_file(dir.path()), None);
    fs::write(dir.path().join(CORE_FILE), "{not json").unwrap();
    assert_eq!(read_core_file(dir.path()), None);
    write_core_file(dir.path(), &record(7, 7801, Some(1_765_090_000_123))).unwrap();
    assert_eq!(
        read_core_file(dir.path()),
        Some(record(7, 7801, Some(1_765_090_000_123)))
    );
    assert_eq!(
        fs::read_to_string(dir.path().join(CORE_FILE)).unwrap(),
        r#"{"pid":7,"port":7801,"startedAt":1765090000123}"#
    );
}

#[test]
fn an_old_core_file_has_no_start_time() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(CORE_FILE), r#"{"pid":7,"port":7801}"#).unwrap();
    assert_eq!(read_core_file(dir.path()), Some(record(7, 7801, None)));
}

#[tokio::test]
async fn start_listens_on_loopback_and_writes_core_json() {
    let dir = tempfile::tempdir().unwrap();
    let platform = FakePlatform::new(dir.path());
    let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .unwrap();
    let data = dir.path().join("data");
    assert_eq!(running.local_addr().ip().to_string(), "127.0.0.1");
    assert_ne!(running.port(), 0);
    assert_eq!(
        running.url(),
        format!("http://127.0.0.1:{}/", running.port())
    );
    assert!(!running.web_found());
    // The creation time comes from the platform (the fake's fixed value), not the clock.
    assert_eq!(
        read_core_file(&data),
        Some(record(
            std::process::id(),
            running.port(),
            Some(FAKE_STARTED_AT)
        ))
    );
    assert_eq!(fs::read_to_string(data.join(TOKEN_FILE)).unwrap().len(), 43);
    assert!(data.join(store::DB_FILE).is_file());

    platform.trigger_shutdown();
    running
        .run_until(platform.wait_for_shutdown())
        .await
        .unwrap();
    assert!(!data.join(CORE_FILE).exists());
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(log.contains(" INFO Started: pid "), "{log}");
    assert!(log.contains(" INFO Stopped."), "{log}");
}

#[tokio::test]
async fn core_json_holds_the_os_creation_time_of_this_process() {
    let dir = tempfile::tempdir().unwrap();
    let native = hub_platform::native();
    let running = start(opts(dir.path()), &*native, Arc::new(SystemClock))
        .await
        .unwrap();
    let data = dir.path().join("data");
    let me = std::process::id();
    let written = read_core_file(&data).unwrap().started_at;
    running.run_until(async { Ok(()) }).await.unwrap();
    assert!(written.is_some());
    assert_eq!(written, native.process_started_at(me));
}

#[tokio::test]
async fn the_port_comes_from_config_json_unless_given() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join(config::CONFIG_FILE),
        format!(r#"{{"port": {free}}}"#),
    )
    .unwrap();
    let platform = FakePlatform::new(dir.path());
    let mut o = opts(dir.path());
    o.port = None;
    let running = start(o, &platform, Arc::new(SystemClock)).await.unwrap();
    assert_eq!(running.port(), free);
    running.run_until(async { Ok(()) }).await.unwrap();
}

#[tokio::test]
async fn a_broken_config_json_stops_the_start_even_with_a_port() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join(config::CONFIG_FILE), r#"{"port": 0}"#).unwrap();
    let platform = FakePlatform::new(dir.path());
    let err = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        "config.json is not valid: \"port\" must be a number from 1 to 65535"
    );
    assert_eq!(err.exit_code(), 3);
    assert!(!data.join(TOKEN_FILE).exists());
    assert_eq!(
        fs::read_to_string(data.join(config::CONFIG_FILE)).unwrap(),
        r#"{"port": 0}"#
    );
}

#[tokio::test]
async fn stop_keeps_core_json_of_another_process() {
    let dir = tempfile::tempdir().unwrap();
    let platform = FakePlatform::new(dir.path());
    let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .unwrap();
    let data = dir.path().join("data");
    let other = record(std::process::id() + 1, 1, Some(5));
    write_core_file(&data, &other).unwrap();
    running.run_until(async { Ok(()) }).await.unwrap();
    assert_eq!(read_core_file(&data), Some(other));
}

#[tokio::test]
async fn second_start_on_the_same_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let platform = FakePlatform::new(dir.path());
    let first = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .unwrap();
    let err = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        format!(
            "Another core is already running for this data folder (pid {}).",
            std::process::id()
        )
    );
    assert_eq!(err.exit_code(), 3);
    first.run_until(async { Ok(()) }).await.unwrap();
}

#[test]
fn locked_without_core_json_omits_the_pid() {
    assert_eq!(
        StartError::Locked(None).to_string(),
        "Another core is already running for this data folder."
    );
}

#[test]
fn exit_codes() {
    let io = || io::Error::other("x");
    for (err, code) in [
        (StartError::Locked(None), 3),
        (StartError::PortInUse(7801), 3),
        (StartError::Config(ConfigError::Invalid("x".into())), 3),
        (StartError::Store(StoreError::Newer), 3),
        (StartError::Lock(io()), 1),
        (StartError::Token(io()), 1),
        (StartError::Listen(1, io()), 1),
        (StartError::CoreFile(io()), 1),
        (StartError::DataDir(PathBuf::from("/x"), io()), 1),
        (
            StartError::Config(ConfigError::Read(PathBuf::from("/x"), io())),
            1,
        ),
    ] {
        assert_eq!(err.exit_code(), code, "{err}");
    }
}

#[test]
fn start_failures_are_appended_to_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    log_start_failure(&data, &StartError::PortInUse(7801));
    log_start_failure(&data, &StartError::Locked(None));
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(
        lines[0].ends_with("Z ERROR Start failed: Port 7801 is in use."),
        "{log}"
    );
}

#[tokio::test]
async fn newer_database_stops_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let conn = store::open(&data).unwrap();
    conn.execute("UPDATE schema_version SET version = 99", [])
        .unwrap();
    drop(conn);
    let platform = FakePlatform::new(dir.path());
    let err = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        "This data folder was created by a newer version."
    );
    assert_eq!(err.exit_code(), 3);
    assert!(!data.join(TOKEN_FILE).exists());
}
