//! A core served in-process on a free port, and a raw HTTP/1.1 client, so tests control every
//! header (or leave Host out).

#![allow(dead_code)]

pub mod live;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hub_core::clock::ManualClock;
use hub_core::server::{RunningServer, ServerConfig, TestHooks, serve};
use hub_core::store;

pub const START: i64 = 1_800_000_000;

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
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
        };
        core.serve();
        core
    }

    fn serve(&mut self) {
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
        };
        let server = self.rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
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
            ..TestHooks::default()
        }
    }

    #[cfg(not(feature = "test-hooks"))]
    fn hooks(&self) -> TestHooks {
        TestHooks::default()
    }

    /// Stops the server and serves the same data folder again, on a new port.
    pub fn restart(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve();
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
