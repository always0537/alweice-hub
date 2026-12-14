//! A fake GitHub Release server for tests: a small HTTP/1.1 server on `127.0.0.1:0` serving
//! `/v<version>/<name>` from memory, like `<base>/v<version>/<name>` on GitHub, and
//! `/latest.json`, like the one on GitHub Pages.
//!
//! ```text
//! let server = FakeRelease::start();
//! server.put("0.3.0", "SHA256SUMS", b"...");
//! server.not_found("0.3.0", "alweice-web.tar.gz");
//! server.put_latest("0.3.0");
//! download_from(&server.base(), "0.3.0", "SHA256SUMS", &to)?;
//! latest_version_from(&server.latest_url(), LATEST_TIMEOUTS)?;
//! assert_eq!(server.requests(), ["/v0.3.0/SHA256SUMS", "/latest.json"]);
//! ```
//!
//! [`FakeRelease::start_on`] `0.0.0.0` serves containers too, and `put_file` serves any path.
//! Paths nothing was `put` for answer 404 too, and `hang` makes one never answer. Each connection
//! serves one request and closes once the client has closed its side.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone)]
enum Answer {
    Bytes(Vec<u8>),
    NotFound,
    Redirect(String),
    /// Keeps the connection open and never answers.
    Hang,
}

#[derive(Default)]
struct State {
    answers: HashMap<String, Answer>,
    requests: Vec<String>,
    /// The connections of `Hang` answers, held open until the server is dropped.
    held: Vec<TcpStream>,
}

pub struct FakeRelease {
    ip: IpAddr,
    port: u16,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

const LATEST_PATH: &str = "/latest.json";

/// How long a connection waits for the client to close after the answer is sent.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

fn path_of(version: &str, name: &str) -> String {
    format!("/v{version}/{name}")
}

fn respond(mut stream: TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    // Skip the headers.
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) if line == "\r\n" || line == "\n" => break,
            Ok(_) => {}
            Err(_) => return,
        }
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .to_string();
    let answer = {
        let mut state = state.lock().expect("fake release state");
        state.requests.push(path.clone());
        state
            .answers
            .get(&path)
            .cloned()
            .unwrap_or(Answer::NotFound)
    };
    let (head, body) = match answer {
        Answer::Hang => {
            state.lock().expect("fake release state").held.push(stream);
            return;
        }
        Answer::Bytes(bytes) => (
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            ),
            bytes,
        ),
        Answer::NotFound => (
            "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\n".to_string(),
            b"Not Found".to_vec(),
        ),
        Answer::Redirect(location) => (
            format!(
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            Vec::new(),
        ),
    };
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
    close_gracefully(&stream, &mut reader);
}

/// Ends the connection only after the client has read the answer: sends FIN, then reads until
/// the client closes (at most `CLOSE_WAIT`). Dropping the socket right after the last write
/// made about one download in ten on Windows CI end with "Peer disconnected" before the body
/// was complete.
fn close_gracefully(stream: &TcpStream, reader: &mut impl Read) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(CLOSE_WAIT));
    let mut buf = [0u8; 4096];
    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
    }
}

impl FakeRelease {
    /// Starts the server on `127.0.0.1` and a free port. It stops when dropped.
    pub fn start() -> FakeRelease {
        FakeRelease::start_on(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }

    /// Starts the server on `ip` and a free port; on `0.0.0.0` a container reaches it too (see
    /// [`FakeRelease::base_for`]). It stops when dropped.
    pub fn start_on(ip: IpAddr) -> FakeRelease {
        let listener =
            TcpListener::bind(SocketAddr::new(ip, 0)).expect("bind the fake release server");
        let port = listener.local_addr().expect("fake release address").port();
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        respond(stream, &state);
                    }
                }
            })
        };
        FakeRelease {
            ip,
            port,
            state,
            stop,
            thread: Some(thread),
        }
    }

    /// `http://127.0.0.1:<port>`, without a trailing `/`.
    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// `http://<host>:<port>`, without a trailing `/`: the address from where `host` names this
    /// machine (for example `host.docker.internal` in a container).
    pub fn base_for(&self, host: &str) -> String {
        format!("http://{host}:{}", self.port)
    }

    /// Serves `bytes` at `path`, which starts with `/` (for example `/install.sh`).
    pub fn put_file(&self, path: &str, bytes: &[u8]) {
        self.set_path(path, Answer::Bytes(bytes.to_vec()));
    }

    /// Serves `bytes` at `/v<version>/<name>`; `version` has no `v`.
    pub fn put(&self, version: &str, name: &str, bytes: &[u8]) {
        self.set(version, name, Answer::Bytes(bytes.to_vec()));
    }

    /// Answers 404 at `/v<version>/<name>`.
    pub fn not_found(&self, version: &str, name: &str) {
        self.set(version, name, Answer::NotFound);
    }

    /// Accepts requests for `/v<version>/<name>` and never answers them: a download that hangs.
    pub fn hang(&self, version: &str, name: &str) {
        self.set(version, name, Answer::Hang);
    }

    /// Answers `302 Found` to `location` at `/v<version>/<name>`.
    pub fn redirect(&self, version: &str, name: &str, location: &str) {
        self.set(version, name, Answer::Redirect(location.to_string()));
    }

    /// Serves `{"version":"<version>"}` at `/latest.json`.
    pub fn put_latest(&self, version: &str) {
        let body = format!("{{\"version\":\"{version}\"}}");
        self.set_path(LATEST_PATH, Answer::Bytes(body.into_bytes()));
    }

    /// `<base>/latest.json`: the address `put_latest` serves.
    pub fn latest_url(&self) -> String {
        format!("{}{LATEST_PATH}", self.base())
    }

    fn set(&self, version: &str, name: &str, answer: Answer) {
        self.set_path(&path_of(version, name), answer);
    }

    fn set_path(&self, path: &str, answer: Answer) {
        self.state
            .lock()
            .expect("fake release state")
            .answers
            .insert(path.to_string(), answer);
    }

    /// The path of every request so far, in order.
    pub fn requests(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("fake release state")
            .requests
            .clone()
    }
}

impl Drop for FakeRelease {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees the flag.
        let ip = match self.ip {
            IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        let _ = TcpStream::connect(SocketAddr::new(ip, self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
