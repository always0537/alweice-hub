//! A core served in-process on a free port, a raw HTTP/1.1 client, so tests control every
//! header (or leave Host out), and a client of its event socket.

#![allow(dead_code)]

pub mod live;
#[cfg(feature = "test-hooks")]
pub mod machines;
#[cfg(feature = "test-hooks")]
pub mod messages;
#[cfg(feature = "test-hooks")]
pub mod plugins;
#[cfg(feature = "test-hooks")]
pub mod push;
pub mod quota;
#[cfg(feature = "test-hooks")]
pub mod remote;
pub mod updater;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hub_core::clock::ManualClock;
use hub_core::server::{RunningServer, ServerConfig, TestHooks, serve};
use hub_core::store;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

pub const START: i64 = 1_800_000_000;

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// `bytes` as text, invalid UTF-8 replaced.
    pub body: String,
    /// The body as it came (without the chunked framing).
    pub bytes: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }

    pub fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
}

fn dechunk(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let Some(end) = rest.windows(2).position(|w| w == b"\r\n") else {
            return out;
        };
        let size_text = String::from_utf8_lossy(&rest[..end]);
        let size = usize::from_str_radix(size_text.split(';').next().unwrap().trim(), 16).unwrap();
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&rest[end + 2..end + 2 + size]);
        rest = &rest[end + 2 + size + 2..];
    }
}

/// Sends `request` as is and reads the answer until the server closes the connection.
pub fn raw(port: u16, request: &[u8]) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(request).unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let split = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no header end: {:?}", String::from_utf8_lossy(&buf)));
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let mut body = buf[split + 4..].to_vec();
    if headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.contains("chunked"))
    {
        body = dechunk(&body);
    }
    Resp {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
        bytes: body,
    }
}

/// A request with `Host: 127.0.0.1:<port>` and `Connection: close` added (unless `headers`
/// already has a Host), and `Content-Length` when there is a body.
pub fn req(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    let mut r = format!("{method} {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        r.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    r.push_str("Connection: close\r\n");
    if let Some(b) = body {
        r.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    r.push_str("\r\n");
    if let Some(b) = body {
        r.push_str(b);
    }
    raw(port, r.as_bytes())
}

pub const JSON: (&str, &str) = ("Content-Type", "application/json");

pub struct TestCore {
    pub rt: tokio::runtime::Runtime,
    pub dir: tempfile::TempDir,
    pub clock: Arc<ManualClock>,
    pub token: String,
    pub port: u16,
    server: Option<RunningServer>,
    /// Serve as if the home folder could not be found.
    pub no_home: bool,
    /// `HUB_TEST_SESSION_SCRIPT`: read every agent's sessions through the script driver on
    /// this file (with the `test-hooks` feature only). Takes effect on `restart()`.
    pub session_script: Option<PathBuf>,
    /// `TestHooks::events_capacity` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub events_capacity: Option<usize>,
    /// `TestHooks::events_ping` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub events_ping: Option<Duration>,
    /// `ServerConfig::proxy_origins`. Takes effect on `restart()`.
    pub proxy_origins: Vec<hub_core::config::ProxyOrigin>,
    /// `TestHooks::git` (with the `test-hooks` feature only): `Some("")` is as if there were no
    /// git. Takes effect on `restart()`.
    pub git: Option<PathBuf>,
    /// `TestHooks::folders_poll` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub folders_poll: Option<Duration>,
    /// `TestHooks::watch_sweep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub watch_sweep: Option<Duration>,
    /// `TestHooks::upload_idle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub upload_idle: Option<Duration>,
    /// `TestHooks::upload_throttle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub upload_throttle: Option<u64>,
    /// `TestHooks::job_item_delay` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub job_item_delay: Option<Duration>,
    /// `TestHooks::transfer_item_delay` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub transfer_item_delay: Option<Duration>,
    /// `TestHooks::quota_idle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub quota_idle: Option<Duration>,
    /// `TestHooks::quota_script` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub quota_script: Option<PathBuf>,
    /// `TestHooks::quota_starts` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<hub_core::server::ReadStarts>,
    /// `TestHooks::sign_in_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub sign_in_limit: Option<Duration>,
    /// `TestHooks::sign_in_keep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub sign_in_keep: Option<Duration>,
    /// `TestHooks::plugin_drivers`. Takes effect on `restart()`.
    #[cfg(feature = "test-hooks")]
    pub plugin_drivers: Option<hub_core::server::PluginDrivers>,
    /// `TestHooks::plugin_job_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_job_limit: Option<Duration>,
    /// `TestHooks::plugin_settle_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_settle_limit: Option<Duration>,
    /// `TestHooks::plugin_sync` (with the `test-hooks` feature only); `None` is an hour, so that
    /// no test is asked for more than it expects. Takes effect on `restart()`.
    pub plugin_sync: Option<Duration>,
    /// `TestHooks::plugin_job_keep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_job_keep: Option<Duration>,
    /// `TestHooks::picture_save_fail` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub picture_save_fail: bool,
    /// `TestHooks::lock_idle_secs` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub lock_idle_secs: Option<i64>,
    /// `TestHooks::ssh_config` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub ssh_config: Option<PathBuf>,
    /// `TestHooks::remote_start_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub remote_start_wait: Option<Duration>,
    /// `TestHooks::relay_grace` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub relay_grace: Option<Duration>,
    /// `TestHooks::relay_pong_timeout` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub relay_pong_timeout: Option<Duration>,
    /// `TestHooks::mail_wait` (with the `test-hooks` feature only). Takes effect on `restart()`.
    pub mail_wait: Option<Duration>,
    /// `TestHooks::request_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub request_wait: Option<Duration>,
    /// `TestHooks::version` (with the `test-hooks` feature only): the version `GET /api/hub`
    /// reports. Takes effect on `restart()`.
    pub version: Option<String>,
    /// `TestHooks::install_base` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub install_base: Option<String>,
    /// `TestHooks::add_hub_id` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub add_hub_id: Option<String>,
    /// `TestHooks::ssh_programs` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    /// `TestHooks::add_hold` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<tokio::sync::Semaphore>>,
    /// `TestHooks::carry_on_hold` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<tokio::sync::Notify>>,
    /// `ServerConfig::updater`; the same one serves again on `restart()`.
    pub updater: Arc<updater::FakeUpdater>,
}

impl TestCore {
    /// `web`: files to put in the web folder, as (relative path, content). Agents live in a home
    /// folder of their own (`home()`), and CLIs are looked for only in `bin()`, which starts
    /// empty.
    pub fn start(web: &[(&str, &str)]) -> TestCore {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["data", "web", "home", "bin"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let web_dir = dir.path().join("web");
        for (path, content) in web {
            let p = web_dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        let clock = Arc::new(ManualClock::new(START));
        let mut core = TestCore {
            rt,
            dir,
            clock,
            token: "test-token-0123456789".to_string(),
            port: 0,
            server: None,
            no_home: false,
            session_script: None,
            events_capacity: None,
            events_ping: None,
            proxy_origins: vec![],
            git: None,
            folders_poll: None,
            watch_sweep: None,
            upload_idle: None,
            upload_throttle: None,
            job_item_delay: None,
            transfer_item_delay: None,
            quota_idle: None,
            quota_script: None,
            #[cfg(feature = "test-hooks")]
            quota_starts: None,
            sign_in_limit: None,
            sign_in_keep: None,
            #[cfg(feature = "test-hooks")]
            plugin_drivers: None,
            plugin_job_limit: None,
            plugin_settle_limit: None,
            plugin_sync: None,
            plugin_job_keep: None,
            picture_save_fail: false,
            lock_idle_secs: None,
            ssh_config: None,
            remote_start_wait: None,
            relay_grace: None,
            relay_pong_timeout: None,
            mail_wait: None,
            request_wait: None,
            version: None,
            install_base: None,
            add_hub_id: None,
            ssh_programs: None,
            #[cfg(feature = "test-hooks")]
            add_hold: None,
            #[cfg(feature = "test-hooks")]
            carry_on_hold: None,
            updater: Arc::default(),
        };
        core.serve();
        core
    }

    fn serve(&mut self) {
        self.serve_on(0);
    }

    /// Serves on `port`, or a new one with 0.
    fn serve_on(&mut self, port: u16) {
        let data = self.data_dir();
        let config = ServerConfig {
            data_dir: data.clone(),
            web_dir: self.web_dir(),
            token: self.token.clone(),
            clock: self.clock.clone(),
            home: (!self.no_home).then(|| self.home()),
            search_path: Some(self.bin().into_os_string()),
            hooks: self.hooks(),
            proxy_origins: self.proxy_origins.clone(),
            askpass_exe: askpass_exe(),
            updater: self.updater.clone(),
            computer_name: "TEST-PC".to_string(),
        };
        let server = self.rt.block_on(async {
            // The port just closed may be held a moment longer.
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let listener = loop {
                match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                    Ok(listener) => break listener,
                    Err(_) if port != 0 && std::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    Err(e) => panic!("bind 127.0.0.1:{port}: {e}"),
                }
            };
            let conn = store::open(&data).unwrap();
            serve(listener, conn, config).await.unwrap()
        });
        self.port = server.local_addr().port();
        self.server = Some(server);
    }

    #[cfg(feature = "test-hooks")]
    fn hooks(&self) -> TestHooks {
        TestHooks {
            session_script: self.session_script.clone(),
            events_capacity: self.events_capacity,
            events_ping: self.events_ping,
            git: self.git.clone(),
            folders_poll: self.folders_poll,
            watch_sweep: self.watch_sweep,
            upload_idle: self.upload_idle,
            upload_throttle: self.upload_throttle,
            job_item_delay: self.job_item_delay,
            transfer_item_delay: self.transfer_item_delay,
            quota_idle: self.quota_idle,
            quota_script: self.quota_script.clone(),
            quota_starts: self.quota_starts.clone(),
            sign_in_limit: self.sign_in_limit,
            sign_in_keep: self.sign_in_keep,
            plugin_drivers: self.plugin_drivers.clone(),
            plugin_job_limit: self.plugin_job_limit,
            plugin_settle_limit: self.plugin_settle_limit,
            plugin_sync: self.plugin_sync.or(Some(Duration::from_secs(60 * 60))),
            plugin_job_keep: self.plugin_job_keep,
            picture_save_fail: self.picture_save_fail,
            lock_idle_secs: self.lock_idle_secs,
            ssh_config: self.ssh_config.clone(),
            remote_start_wait: self.remote_start_wait,
            relay_grace: self.relay_grace,
            relay_pong_timeout: self.relay_pong_timeout,
            mail_wait: self.mail_wait,
            request_wait: self.request_wait,
            version: self.version.clone(),
            install_base: self.install_base.clone(),
            add_hub_id: self.add_hub_id.clone(),
            ssh_programs: self.ssh_programs.clone(),
            add_hold: self.add_hold.clone(),
            carry_on_hold: self.carry_on_hold.clone(),
            ..TestHooks::default()
        }
    }

    #[cfg(not(feature = "test-hooks"))]
    fn hooks(&self) -> TestHooks {
        TestHooks::default()
    }

    /// Stops the server; `restart()` serves the same data folder again.
    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
    }

    /// Stops the server and serves the same data folder again, on a new port.
    pub fn restart(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve();
    }

    /// [`TestCore::restart`] on the same port, as a remote core installed again by hand is.
    pub fn restart_on_same_port(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve_on(self.port);
    }

    /// Ends the sessions as the core does when it stops (`Sessions::shutdown`); `restart()`
    /// and dropping the core do not.
    pub fn shutdown_sessions(&self) {
        self.rt
            .block_on(self.server.as_ref().unwrap().sessions().shutdown());
    }

    /// The agents' MCP endpoint, to get a key for `/mcp` with `prepare_launch`.
    pub fn agent_mcp(&self) -> Arc<hub_core::agent_mcp::AgentMcp> {
        self.server.as_ref().unwrap().agent_mcp()
    }

    /// The session list of the running core, to publish events on its bus.
    pub fn sessions(&self) -> Arc<hub_core::sessions::Sessions> {
        self.server.as_ref().unwrap().sessions()
    }

    pub fn relay(&self) -> hub_core::machines::relay::Relay {
        self.server.as_ref().unwrap().relay()
    }

    /// The remote machines of the running core.
    pub fn machines(&self) -> Arc<hub_core::machines::Machines> {
        self.server.as_ref().unwrap().machines()
    }

    /// `RunningServer::data_request_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn data_request(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.data_request_for_test(id, method, path, body))
    }

    /// `RunningServer::data_stream_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn data_stream(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.data_stream_for_test(id, method, path, body))
    }

    /// How many event sockets another Hub relays this core through now (`relay=1`).
    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        self.server.as_ref().unwrap().relays()
    }

    /// How many browsers count for the quota service now.
    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        self.server.as_ref().unwrap().browsers()
    }

    /// `RunningServer::run_transfer_for_test`: how the transfer ended.
    #[cfg(feature = "test-hooks")]
    pub fn run_transfer(
        &self,
        op: &str,
        from: &str,
        paths: Vec<String>,
        to: &str,
        dest: &str,
        no_trash: Option<&str>,
    ) -> String {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.run_transfer_for_test(op, from, paths, to, dest, no_trash))
    }

    /// `RunningServer::notify_stuck_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn notify_stuck_for_test(&self, id: &str) {
        let server = self.server.as_ref().unwrap();
        self.rt.block_on(server.notify_stuck_for_test(id));
    }

    /// `RunningServer::transfer_write_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_write(
        &self,
        m: &str,
        id: &str,
        dest: &str,
        offset: u64,
        len: u64,
        body: Vec<u8>,
    ) -> String {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.transfer_write_for_test(m, id, dest, offset, len, body))
    }

    /// How many file ids of transfers the core keeps a part's state for.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.server.as_ref().unwrap().transfer_parts_kept()
    }

    /// How many folders the system watches for the file watches now.
    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.server.as_ref().unwrap().watched_dirs()
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// The only folder searched for agent CLIs.
    pub fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    pub fn data_dir(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn web_dir(&self) -> PathBuf {
        self.dir.path().join("web")
    }

    pub fn db(&self) -> rusqlite::Connection {
        store::open(&self.data_dir()).unwrap()
    }

    pub fn req(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Resp {
        req(self.port, method, path, headers, body)
    }

    pub fn set_password(&self, password: &str) {
        hub_core::auth::set_password(&mut self.db(), password).unwrap();
    }

    pub fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    pub fn get(&self, path: &str) -> Resp {
        self.req("GET", path, &[], None)
    }
}

impl Drop for TestCore {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            let _ = self.rt.block_on(server.stop());
        }
    }
}

/// Where the `alweice-hub` of this build is (`target/<profile>/`, above the test executable's
/// `deps/` or `build/<package>/<hash>/out/`), as `hub_ssh::testing::hub_exe` finds it. Not
/// checked: only adding a machine with a password runs it, and most tests never build it.
pub fn askpass_exe() -> PathBuf {
    let test_exe = std::env::current_exe().unwrap();
    let profile = test_exe
        .ancestors()
        .find(|dir| dir.ends_with("deps") || dir.ends_with("build"))
        .and_then(Path::parent)
        .unwrap_or(Path::new(""));
    profile.join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX))
}

/// Every file under `dir`, recursively.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// A client's end of the event socket.
pub type Socket = WebSocket<TcpStream>;

/// Upgrades `/api/events?<query>` with these headers added (a `Host` here replaces the right
/// one). The answer's status and body when the server refused.
pub fn try_connect(
    c: &TestCore,
    query: &str,
    headers: &[(&str, &str)],
) -> Result<Socket, (u16, String)> {
    let url = format!("ws://127.0.0.1:{}/api/events?{query}", c.port);
    let mut request = url.into_client_request().unwrap();
    for (k, v) in headers {
        request.headers_mut().insert(
            HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    let stream = TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    match tungstenite::client::client(request, stream) {
        Ok((socket, response)) => {
            assert_eq!(response.status(), 101);
            Ok(socket)
        }
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response))) => {
            let body = response
                .body()
                .as_deref()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            Err((response.status().as_u16(), body))
        }
        Err(e) => panic!("{e}"),
    }
}

/// Reads one message from a socket made by [`try_connect`], reading again when a signal
/// interrupted the read. Every other result, error or not, is the caller's to handle.
///
/// Why: that socket has a read timeout (`SO_RCVTIMEO`), and on Linux a `recv` on such a socket
/// that a signal handler interrupts fails with EINTR (`ErrorKind::Interrupted`) instead of
/// starting over, even when the handler has `SA_RESTART` (signal(7)). The signal comes from the
/// test's own process: tokio installs a SIGCHLD handler for the child processes the core starts
/// (git, agents), and any thread may take it. That is not a failure of the socket, so only that
/// error is read again; tungstenite keeps what it has read so far when the stream fails, so
/// nothing is lost or read twice. A timeout, a closed connection or any other error comes back
/// unchanged. `src/startup/tests.rs` (`watch_events`) does the same in place: it cannot use
/// this module.
pub fn read_message(socket: &mut Socket) -> tungstenite::Result<Message> {
    loop {
        match socket.read() {
            Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

/// The next message; pings and pongs are skipped.
pub fn next(socket: &mut Socket) -> Value {
    loop {
        match read_message(socket).unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// Signs in with the password ([`live::PASSWORD`]); the `Cookie` header value.
pub fn sign_in(c: &TestCore) -> String {
    let body = json!({ "password": live::PASSWORD }).to_string();
    let r = c.req("POST", "/api/auth/login", &[JSON], Some(&body));
    assert_eq!(r.status, 204, "{}", r.body);
    r.header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// The `Origin` of the core's own pages.
pub fn origin(c: &TestCore) -> String {
    format!("http://127.0.0.1:{}", c.port)
}

/// The SHA-256 of `text`, in lowercase hexadecimal.
pub fn sha256(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}
