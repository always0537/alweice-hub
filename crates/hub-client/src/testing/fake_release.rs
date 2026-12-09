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
//! Paths nothing was `put` for answer 404 too. Each connection serves one request and closes.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Clone)]
enum Answer {
    Bytes(Vec<u8>),
    NotFound,
    Redirect(String),
}

#[derive(Default)]
struct State {
    answers: HashMap<String, Answer>,
    requests: Vec<String>,
}

pub struct FakeRelease {
    port: u16,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

const LATEST_PATH: &str = "/latest.json";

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
    // TEMPORARY (do not merge): say when the server side fails to send.
    if let Err(e) = stream.write_all(head.as_bytes()) {
        eprintln!("TMP_SERVER {path}: head write failed: {e:?}");
    }
    if let Err(e) = stream.write_all(&body) {
        eprintln!("TMP_SERVER {path}: body write failed ({} bytes): {e:?}", body.len());
    }
    let _ = stream.flush();

    // TEMPORARY (do not merge): what is still unread when the server closes, then a graceful
    // close: send FIN, read until the client closes, only then drop the socket.
    let buffered = reader.buffer().len();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let drain_started = std::time::Instant::now();
    let mut drained = 0usize;
    let mut first: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match std::io::Read::read(&mut reader, &mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if first.len() < 64 {
                    first.extend_from_slice(&buf[..n.min(64)]);
                }
                drained += n;
            }
            Err(_) => break,
        }
    }
    if let Some(log) = std::env::var_os("TMP_FLAKE_LOG") {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            let _ = writeln!(
                f,
                "{path} buffered={buffered} drained={drained} wait_ms={} first={:?}",
                drain_started.elapsed().as_millis(),
                String::from_utf8_lossy(&first)
            );
        }
    }
}

impl FakeRelease {
    /// Starts the server on `127.0.0.1` and a free port. It stops when dropped.
    pub fn start() -> FakeRelease {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the fake release server");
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

    /// Serves `bytes` at `/v<version>/<name>`; `version` has no `v`.
    pub fn put(&self, version: &str, name: &str, bytes: &[u8]) {
        self.set(version, name, Answer::Bytes(bytes.to_vec()));
    }

    /// Answers 404 at `/v<version>/<name>`.
    pub fn not_found(&self, version: &str, name: &str) {
        self.set(version, name, Answer::NotFound);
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
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
