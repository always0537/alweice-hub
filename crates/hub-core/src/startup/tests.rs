use super::*;
use crate::clock::SystemClock;
use hub_platform::pty::FakePtyHost;
use hub_platform::{FAKE_STARTED_AT, FakePlatform};

fn opts(dir: &Path) -> ServeOptions {
    ServeOptions {
        data_dir: dir.join("data"),
        port: Some(0),
        web_dir: dir.join("web"),
        home: Some(dir.join("home")),
        search_path: None,
        hooks: TestHooks::default(),
        updater: Arc::new(NoUpdate),
        pty: Arc::new(FakePtyHost::default()),
    }
}

struct NoUpdate;

impl Updater for NoUpdate {
    fn latest(&self) -> Option<String> {
        None
    }

    fn check(&self) {}

    fn is_newer(&self, _: &str, _: &str) -> bool {
        false
    }

    fn start(&self) -> Result<(), crate::self_update::StartFailure> {
        unreachable!()
    }

    fn prepare(
        &self,
        _: crate::self_update::AskedBy,
    ) -> Result<(), crate::self_update::StartFailure> {
        unreachable!()
    }

    fn install(
        &self,
        _: &str,
        _: crate::self_update::AskedBy,
    ) -> Result<(), crate::self_update::StartFailure> {
        unreachable!()
    }

    fn discard(&self) {}

    fn installing(&self) -> bool {
        false
    }

    fn result(&self) -> Option<crate::self_update::Progress> {
        None
    }

    fn clear(&self) {}

    fn release(&self, _: &str) -> crate::self_update::Release {
        crate::self_update::Release::Off
    }
}

fn record(pid: u32, port: u16, started_at: Option<u64>) -> CoreFile {
    CoreFile {
        pid,
        port,
        started_at,
        hub_id: None,
        bound_to_session: false,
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
        r#"{"pid":7,"port":7801,"startedAt":1765090000123,"boundToSession":false}"#
    );
    let with_id = CoreFile {
        hub_id: Some("01JF3Q8V7N2M4K5P6R7S8T9V0W".to_string()),
        bound_to_session: true,
        ..record(7, 7801, Some(1_765_090_000_123))
    };
    write_core_file(dir.path(), &with_id).unwrap();
    assert_eq!(read_core_file(dir.path()), Some(with_id));
    assert_eq!(
        fs::read_to_string(dir.path().join(CORE_FILE)).unwrap(),
        r#"{"pid":7,"port":7801,"startedAt":1765090000123,"hubId":"01JF3Q8V7N2M4K5P6R7S8T9V0W","boundToSession":true}"#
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
    let hub_id = store::hub_id(&store::open(&data).unwrap()).unwrap();
    assert!(hub_id.is_some());
    assert_eq!(
        read_core_file(&data),
        Some(CoreFile {
            hub_id,
            ..record(std::process::id(), running.port(), Some(FAKE_STARTED_AT))
        })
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

#[tokio::test(flavor = "multi_thread")]
async fn stopping_ends_the_terminals_too() {
    let dir = tempfile::tempdir().unwrap();
    let platform = FakePlatform::new(dir.path());
    let pty = FakePtyHost::default();
    let opts = ServeOptions {
        pty: Arc::new(pty.clone()),
        ..opts(dir.path())
    };
    let running = start(opts, &platform, Arc::new(SystemClock)).await.unwrap();
    let data = dir.path().join("data");
    let mut conn = store::open(&data).unwrap();
    hub_base::auth::set_password(&mut conn, hub_base::testing::PASSWORD).unwrap();
    let token = fs::read_to_string(data.join(TOKEN_FILE)).unwrap();
    let body = serde_json::json!({ "shell": "cmd", "cwd": dir.path() }).to_string();
    let port = running.port();
    let asked = tokio::task::spawn_blocking(move || {
        let headers = [
            ("Authorization", &*format!("Bearer {token}")),
            ("X-Alweice-Via", "browser"),
            hub_base::testing::JSON,
        ];
        hub_base::testing::req(port, "POST", "/api/terminals", &headers, Some(&body))
    });
    let created = asked.await.unwrap();
    assert_eq!(created.status, 201, "{}", created.body);

    running.run_until(async { Ok(()) }).await.unwrap();
    assert_eq!(pty.opened()[0].ends(), 1);
    let sql = "SELECT end_reason FROM terminals";
    let reason: String = conn.query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(reason, "hub-stopped");
}

#[tokio::test]
async fn core_json_says_whether_the_core_is_bound_to_its_session() {
    for bound in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let platform = FakePlatform::new(dir.path());
        platform.state().bound_to_session = bound;
        let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .unwrap();
        let data = dir.path().join("data");
        assert_eq!(read_core_file(&data).unwrap().bound_to_session, bound);
        let text = fs::read_to_string(data.join(CORE_FILE)).unwrap();
        assert!(
            text.contains(&format!(r#""boundToSession":{bound}"#)),
            "{text}"
        );
        running.run_until(async { Ok(()) }).await.unwrap();
    }
}

#[tokio::test]
async fn core_json_keeps_the_hub_id_across_starts() {
    let dir = tempfile::tempdir().unwrap();
    let platform = FakePlatform::new(dir.path());
    let data = dir.path().join("data");
    let mut seen = Vec::new();
    for _ in 0..2 {
        let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .unwrap();
        seen.push(read_core_file(&data).unwrap().hub_id.unwrap());
        running.run_until(async { Ok(()) }).await.unwrap();
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(
        store::hub_id(&store::open(&data).unwrap()).unwrap(),
        Some(seen[0].clone())
    );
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
async fn the_data_folder_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let native = hub_platform::native();
    let running = start(opts(dir.path()), &*native, Arc::new(SystemClock))
        .await
        .unwrap();
    let problem = hub_platform::testing::private_dir_problem(&dir.path().join("data")).unwrap();
    running.run_until(async { Ok(()) }).await.unwrap();
    assert_eq!(problem, None);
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
async fn a_bad_proxy_origin_stops_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let text = r#"{"proxyOrigins": ["https://*.ts.net"]}"#;
    fs::write(data.join(config::CONFIG_FILE), text).unwrap();
    let platform = FakePlatform::new(dir.path());
    let err = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        "config.json is not valid: \"proxyOrigins\": \"https://*.ts.net\": wildcards are not supported; add each address."
    );
    assert_eq!(err.exit_code(), 3);
    assert!(!data.join(TOKEN_FILE).exists());
    assert_eq!(
        fs::read_to_string(data.join(config::CONFIG_FILE)).unwrap(),
        text
    );
}

#[tokio::test]
async fn proxy_origins_do_not_change_the_listen_address() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join(config::CONFIG_FILE),
        r#"{"proxyOrigins": ["https://mypc.example.ts.net"]}"#,
    )
    .unwrap();
    let platform = FakePlatform::new(dir.path());
    let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
        .await
        .unwrap();
    assert_eq!(running.local_addr().ip().to_string(), "127.0.0.1");
    running.run_until(async { Ok(()) }).await.unwrap();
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

#[cfg(feature = "test-hooks")]
fn watch_events(
    port: u16,
    token: String,
) -> (std::sync::mpsc::Receiver<()>, std::thread::JoinHandle<u16>) {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::{self, Message};

    let (hello, got_hello) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut request = format!("ws://127.0.0.1:{port}/api/events?since=0")
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        let stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        let (mut socket, _) = tungstenite::client::client(request, stream).unwrap();
        loop {
            // A signal can end a read on a socket with a timeout with EINTR.
            let message = match socket.read() {
                Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::Interrupted => {
                    continue;
                }
                result => result.unwrap(),
            };
            match message {
                Message::Text(text) if text.contains("\"hello\"") => hello.send(()).unwrap(),
                Message::Close(frame) => return frame.map_or(0, |f| f.code.into()),
                _ => {}
            }
        }
    });
    (got_hello, reader)
}

#[cfg(feature = "test-hooks")]
struct ScriptedCore {
    running: Running,
    platform: FakePlatform,
    agent: String,
    data: PathBuf,
    work: PathBuf,
    log: PathBuf,
}

#[cfg(feature = "test-hooks")]
impl ScriptedCore {
    async fn create(&self, text: &str) -> hub_sessions::sessions::SessionView {
        let sessions = self.running.server.sessions();
        let work = self.work.to_string_lossy();
        sessions.create(&self.agent, &work, text).await.unwrap()
    }
}

#[cfg(feature = "test-hooks")]
fn calls_in(log: &Path) -> Vec<serde_json::Value> {
    let text = fs::read_to_string(log).unwrap_or_default();
    let calls = text.lines().map(|l| serde_json::from_str(l).unwrap());
    calls.collect()
}

#[cfg(feature = "test-hooks")]
async fn start_with_stubborn_agents(dir: &Path) -> ScriptedCore {
    use hub_agent::registry::{self, NewAgent};
    use hub_agent::{AgentEnv, Kinds, adapters};
    use hub_platform::testing::write_fake_cli;

    let (data, home, bin, work) = (
        dir.join("data"),
        dir.join("home"),
        dir.join("bin"),
        dir.join("work"),
    );
    for d in [&data, &home, &bin, &work] {
        fs::create_dir_all(d).unwrap();
    }
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude").join(".credentials.json"), "").unwrap();
    write_fake_cli(&bin, "claude", "1.0 (Claude Code)").unwrap();
    let env = AgentEnv {
        home: home.clone(),
        search_path: Some(bin.clone().into_os_string()),
    };
    let agent = {
        let mut conn = store::open(&data).unwrap();
        let new = NewAgent {
            kind: "claude",
            dir: None,
            name: "work",
        };
        let prepared = registry::prepare(&env, new, &Kinds::new(adapters::ALL)).unwrap();
        registry::insert(&mut conn, &prepared).unwrap()
    };
    let script = dir.join("script.json");
    let log = dir.join("script.log");
    fs::write(
        &script,
        serde_json::json!({"live": {"close": {"exit": false}}, "log": log}).to_string(),
    )
    .unwrap();

    let mut options = opts(dir);
    options.home = Some(home);
    options.search_path = Some(bin.into_os_string());
    options.hooks.sessions.session_script = Some(script);
    let platform = FakePlatform::new(dir);
    let running = start(options, &platform, Arc::new(SystemClock))
        .await
        .unwrap();
    ScriptedCore {
        running,
        platform,
        agent: agent.id,
        data,
        work,
        log,
    }
}

#[cfg(feature = "test-hooks")]
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_with_a_reason_keeps_the_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let core = start_with_stubborn_agents(dir.path()).await;
    let session = core.create("hi").await;
    let kept = |data: &Path| -> Vec<(String, String)> {
        let conn = store::open(data).unwrap();
        let sql = "SELECT session_id, event FROM session_returns";
        let mut stmt = conn.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.unwrap().map(Result::unwrap).collect()
    };
    let asked_to_end = |log: &Path| calls_in(log).iter().any(|c| c["call"] == "close");

    let (data, log, port) = (core.data.clone(), core.log.clone(), core.running.port());
    let token = fs::read_to_string(data.join(TOKEN_FILE)).unwrap();
    let locked = store::open(&data).unwrap();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let asking = tokio::task::spawn_blocking(move || {
        let bearer = format!("Bearer {token}");
        let headers = [("Authorization", &*bearer), hub_base::testing::JSON];
        let body = Some(r#"{"reason":"update"}"#);
        let r = hub_base::testing::req(port, "POST", "/api/hub/stop", &headers, body);
        assert_eq!(r.status, 202, "{}", r.body);
        let began = std::time::Instant::now();
        hub_base::testing::wait_until("the stop to begin", || !data.join(CORE_FILE).exists());
        assert!(!asked_to_end(&log));
        locked.execute_batch("COMMIT").unwrap();
        hub_base::testing::wait_until("the agent to be asked to end", || asked_to_end(&log));
        (kept(&data), began)
    });
    core.running
        .run_until(std::future::pending())
        .await
        .unwrap();
    let ended = std::time::Instant::now();
    let (kept, began) = asking.await.unwrap();
    assert_eq!(kept, [(session.id, "update".to_string())]);
    let took = ended - began;
    assert!(took < std::time::Duration::from_secs(4), "{took:?}");
    assert!(calls_in(&core.log).iter().any(|c| c["call"] == "kill"));
}

#[cfg(feature = "test-hooks")]
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_live_sessions_within_four_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let core = start_with_stubborn_agents(dir.path()).await;
    let session = core.create("hi").await;
    let ScriptedCore {
        running,
        platform,
        data,
        log,
        ..
    } = core;
    let token = fs::read_to_string(data.join(TOKEN_FILE)).unwrap();
    let (got_hello, reader) = watch_events(running.port(), token);
    tokio::task::spawn_blocking(move || got_hello.recv().unwrap())
        .await
        .unwrap();

    let began = std::time::Instant::now();
    platform.trigger_shutdown();
    running
        .run_until(platform.wait_for_shutdown())
        .await
        .unwrap();
    let took = began.elapsed();
    assert!(took < std::time::Duration::from_secs(4), "{took:?}");

    let calls = calls_in(&log);
    for call in ["close", "kill"] {
        assert!(
            calls
                .iter()
                .any(|c| c["call"] == call && c["agentSessionId"] == session.agent_session_id),
            "{call}: {calls:?}"
        );
    }
    let code = tokio::task::spawn_blocking(move || reader.join().unwrap())
        .await
        .unwrap();
    assert_eq!(code, 1001);
}

#[cfg(feature = "test-hooks")]
#[test]
fn stop_closes_event_sockets_before_returning() {
    let dir = tempfile::tempdir().unwrap();
    let platform = FakePlatform::new(dir.path());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let running = rt
        .block_on(start(opts(dir.path()), &platform, Arc::new(SystemClock)))
        .unwrap();
    let token = fs::read_to_string(dir.path().join("data").join(TOKEN_FILE)).unwrap();
    let (got_hello, reader) = watch_events(running.port(), token);
    got_hello.recv().unwrap();
    rt.block_on(running.run_until(async { Ok(()) })).unwrap();
    drop(rt);
    assert_eq!(reader.join().unwrap(), 1001);
}
