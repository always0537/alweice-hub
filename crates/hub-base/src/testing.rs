//! What the integration tests of every part use: a raw HTTP/1.1 client, so tests control every
//! header (or leave Host out), a client of the event socket, signing in and waiting.
//! [`PartCore`] serves one part for them.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

use crate::tool::Asker;

mod events;
mod part_core;

pub use part_core::PartCore;

/// An agent that starts for `session` in `cwd`, when it does not matter which one.
pub fn asker(session: &str, cwd: &Path) -> Asker {
    Asker {
        session: session.to_string(),
        agent: "agent".to_string(),
        kind: "kind".to_string(),
        cwd: cwd.to_path_buf(),
    }
}

/// What a test core's clock says at first.
pub const START: i64 = 1_800_000_000;

pub const PASSWORD: &str = "pw-Kq7!zR2w";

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

/// Sends requests to the core on `port`, whose token is `token`.
pub struct Client {
    pub port: u16,
    pub token: String,
}

impl Client {
    pub fn req(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Resp {
        req(self.port, method, path, headers, body)
    }

    pub fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    pub fn get(&self, path: &str) -> Resp {
        self.req("GET", path, &[], None)
    }
}

/// Listens on `port` of 127.0.0.1, or on a free one with 0.
pub async fn bind(port: u16) -> tokio::net::TcpListener {
    // The port just closed may be held a moment longer.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => return listener,
            Err(_) if port != 0 && Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) => panic!("bind 127.0.0.1:{port}: {e}"),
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
    c: &Client,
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
/// unchanged.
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

/// Signs in with the password ([`PASSWORD`]); the `Cookie` header value.
pub fn sign_in(c: &Client) -> String {
    let body = json!({ "password": PASSWORD }).to_string();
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
pub fn origin(c: &Client) -> String {
    format!("http://127.0.0.1:{}", c.port)
}

/// Sends with the token, as one other Hub would: it remembers the launch each start gives and
/// shows it with every later request about that session.
pub fn send(c: &Client, method: &str, path: &str, body: Option<&str>) -> Resp {
    let (bearer, launch) = (c.bearer(), launch_for(path));
    let mut headers = vec![("Authorization", bearer.as_str()), JSON];
    if let Some(launch) = &launch {
        headers.push((LAUNCH, launch));
    }
    let r = c.req(method, path, &headers, body);
    remember_launch(&r);
    r
}

const LAUNCH: &str = "x-alweice-launch";

/// The launches given in this process, by session. The ids are ULIDs: no two cores share one.
static LAUNCHES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn launch_for(path: &str) -> Option<String> {
    let id = path.strip_prefix("/api/sessions/")?.split('/').next()?;
    let launches = LAUNCHES.lock().unwrap_or_else(PoisonError::into_inner);
    launches.as_ref()?.get(id).cloned()
}

fn remember_launch(r: &Resp) {
    if let Some((id, launch)) = r.header(LAUNCH).and_then(|v| v.split_once(':')) {
        LAUNCHES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .insert(id.to_string(), launch.to_string());
    }
}

pub fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
    assert_eq!(
        r.header("content-type"),
        Some("application/json"),
        "{}",
        r.body
    );
}

/// A request signed in as the browser: the cookie, and for a write the page's `Origin` and a
/// JSON body.
pub fn browser(c: &Client, cookie: &str, method: &str, path: &str, body: Option<&str>) -> Resp {
    let origin = origin(c);
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(("Origin", &origin));
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

/// The same with the CLI's token ([`send`]).
pub fn with_token(c: &Client, method: &str, path: &str, body: Option<&str>) -> Resp {
    send(c, method, path, body)
}

/// Asks `check` every 20 ms until it holds; fails the test after 20 seconds.
pub fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Polls `check` until it is true; panics after `within`.
pub fn eventually(within: Duration, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !check() {
        assert!(Instant::now() < deadline, "not within {within:?}: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}
