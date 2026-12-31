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

mod app;
mod events;
mod part_core;
mod part_env;
mod writing;

pub use app::App;
pub use part_core::PartCore;
pub use part_env::part_env;
pub use writing::while_writing;

pub const START: i64 = 1_800_000_000;

pub const PASSWORD: &str = "pw-Kq7!zR2w";

pub const TOKEN: &str = "test-token-0123456789";

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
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

    pub fn cookie(&self) -> String {
        let set = self.header("set-cookie").unwrap();
        set.split(';').next().unwrap().to_string()
    }

    pub async fn of(response: axum::response::Response) -> Resp {
        let (head, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        Resp {
            status: head.status.as_u16(),
            headers: head
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_string()))
                .collect(),
            body: String::from_utf8_lossy(&bytes).into_owned(),
            bytes: bytes.to_vec(),
        }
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

pub fn askpass_exe() -> PathBuf {
    let test_exe = std::env::current_exe().unwrap();
    let profile = test_exe
        .ancestors()
        .find(|dir| dir.ends_with("deps") || dir.ends_with("build"))
        .and_then(Path::parent)
        .unwrap_or(Path::new(""));
    profile.join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX))
}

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

pub type Socket = WebSocket<TcpStream>;

pub fn try_connect(
    c: &Client,
    query: &str,
    headers: &[(&str, &str)],
) -> Result<Socket, (u16, String)> {
    try_connect_at(c, &format!("/api/events?{query}"), headers)
}

pub fn try_connect_at(
    c: &Client,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<Socket, (u16, String)> {
    let url = format!("ws://127.0.0.1:{}{path}", c.port);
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

/// On Linux a `recv` on a socket with a read timeout fails with EINTR when a signal handler
/// interrupts it, even with `SA_RESTART` (signal(7)); tokio's SIGCHLD handler does that here.
/// tungstenite keeps what it has read so far, so reading again loses nothing.
pub fn read_message(socket: &mut Socket) -> tungstenite::Result<Message> {
    loop {
        match socket.read() {
            Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

pub fn next(socket: &mut Socket) -> Value {
    loop {
        match read_message(socket).unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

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

pub fn origin(c: &Client) -> String {
    format!("http://127.0.0.1:{}", c.port)
}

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

pub fn browser(c: &Client, cookie: &str, method: &str, path: &str, body: Option<&str>) -> Resp {
    let origin = origin(c);
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(("Origin", &origin));
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

pub fn with_token(c: &Client, method: &str, path: &str, body: Option<&str>) -> Resp {
    send(c, method, path, body)
}

pub fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn eventually(within: Duration, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !check() {
        assert!(Instant::now() < deadline, "not within {within:?}: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}
