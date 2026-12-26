//! Web Push seen from outside: a fake push service on 127.0.0.1 (test builds take `http://`
//! there), browsers that turn notifications on (`hub_core::push_testing::TestBrowser`, which
//! decrypts what the core sends), and sessions whose notices are pushed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_core::push_testing::TestBrowser;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::live::{self, create, create_body, list, on_prompt, turn_done, work_text, write_script};
use super::{JSON, Resp, TestCore, sign_in};

/// How long a test waits for the push service to get a request.
pub const WAIT: Duration = Duration::from_secs(20);

/// A request a fake push service got.
#[derive(Debug)]
pub struct Got {
    /// The last part of the endpoint's path: which subscription it was for.
    pub name: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// When it came in; its answer goes out no sooner than its delay after that.
    pub at: Instant,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The payload, decrypted by `browser`, as JSON.
    pub fn payload(&self, browser: &TestBrowser) -> Value {
        let plain = browser.decrypt(&self.body).unwrap();
        serde_json::from_slice(&plain).unwrap()
    }
}

/// How a fake push service answers one subscription: this status, after this long.
#[derive(Debug, Clone, Copy)]
pub struct Answer {
    pub status: u16,
    pub delay: Duration,
}

/// A push service on 127.0.0.1. Every endpoint `…/push/<name>` is a subscription; each gets
/// `201` at once unless [`PushService::answer`] said otherwise. Each connection is served on
/// its own thread, so a slow answer holds up no other.
pub struct PushService {
    pub base: String,
    pub got: Receiver<Got>,
    pub answers: Arc<Mutex<HashMap<String, Answer>>>,
}

impl PushService {
    pub fn start() -> PushService {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (sent, got) = channel();
        let answers: Arc<Mutex<HashMap<String, Answer>>> = Arc::default();
        let to_answers = answers.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let (sent, answers) = (sent.clone(), to_answers.clone());
                thread::spawn(move || serve_one(stream, &sent, &answers));
            }
        });
        PushService { base, got, answers }
    }

    pub fn endpoint(&self, name: &str) -> String {
        format!("{}/push/{name}", self.base)
    }

    /// Answers `name`'s requests with `status` after `delay`.
    pub fn answer(&self, name: &str, status: u16, delay: Duration) {
        self.answers
            .lock()
            .unwrap()
            .insert(name.to_string(), Answer { status, delay });
    }

    /// The next request that came in; fails the test when none comes.
    pub fn next(&self) -> Got {
        self.got.recv_timeout(WAIT).expect("no push came")
    }
}

pub fn serve_one(stream: TcpStream, sent: &Sender<Got>, answers: &Mutex<HashMap<String, Answer>>) {
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default().to_string();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() {
            return;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (n, v) = header.split_once(':').unwrap();
        headers.push((n.trim().to_string(), v.trim().to_string()));
    }
    let length = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, v)| v.parse().unwrap());
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let answer = answers
        .lock()
        .unwrap()
        .get(&name)
        .copied()
        .unwrap_or(Answer {
            status: 201,
            delay: Duration::ZERO,
        });
    let _ = sent.send(Got {
        name,
        headers,
        body,
        at: Instant::now(),
    });
    thread::sleep(answer.delay);
    let response = format!(
        "HTTP/1.1 {} Answer\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        answer.status
    );
    let _ = (&stream).write_all(response.as_bytes());
}

/// A request with the cookie (and the JSON content type for anything but GET).
pub fn with_cookie(
    c: &TestCore,
    method: &str,
    path: &str,
    cookie: &str,
    body: Option<&str>,
) -> Resp {
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

/// What `PushSubscription.toJSON()` gives for `endpoint` and `browser`'s keys, with `test`
/// when given.
pub fn sub_body(endpoint: &str, browser: &TestBrowser, test: Option<bool>) -> Value {
    let mut body = json!({
        "endpoint": endpoint,
        "keys": { "p256dh": browser.p256dh_b64(), "auth": browser.auth_b64() },
    });
    if let Some(test) = test {
        body["test"] = json!(test);
    }
    body
}

/// `PUT /api/push/subscription` with the cookie and this body.
pub fn subscribe(c: &TestCore, cookie: &str, body: &Value) -> Resp {
    with_cookie(
        c,
        "PUT",
        "/api/push/subscription",
        cookie,
        Some(&body.to_string()),
    )
}

/// A script whose sessions each get a new agent id; prompts make turns with `steps`.
pub fn new_ids(steps: Value) -> Value {
    live::live(json!({"agentSessionId": null}), on_prompt(steps))
}

/// Signs a browser in and turns its notifications on, at the push service's `name`.
pub fn turned_on(c: &TestCore, service: &PushService, name: &str) -> (String, TestBrowser) {
    let cookie = sign_in(c);
    let browser = TestBrowser::new();
    let r = subscribe(
        c,
        &cookie,
        &sub_body(&service.endpoint(name), &browser, None),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    (cookie, browser)
}

/// Starts a session from the web app (`cookie`), which makes it this core's own; its turn makes
/// `steps`. Its id.
pub fn page_session(c: &TestCore, cookie: &str, agent: &str, steps: Value) -> String {
    write_script(c, new_ids(steps));
    let body = create_body(agent, &work_text(c), "Fix login bug");
    let r = with_cookie(c, "POST", "/api/sessions", cookie, Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// [`page_session`] whose turn ends well.
pub fn page_done_session(c: &TestCore, cookie: &str, agent: &str) -> String {
    page_session(c, cookie, agent, json!([turn_done()]))
}

/// Starts a session with the token, which makes it another Hub's; its turn makes `steps`. Its id.
pub fn session(c: &TestCore, agent: &str, steps: Value) -> String {
    write_script(c, new_ids(steps));
    create(c, agent, "Fix login bug")["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// [`session`] whose turn ends well.
pub fn done_session(c: &TestCore, agent: &str) -> String {
    session(c, agent, json!([turn_done()]))
}

/// The title `GET /api/sessions` lists for session `id`.
pub fn listed_title(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))["title"]
        .clone()
}

/// The `Topic` of session `id`'s pushes.
pub fn topic(id: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(id.as_bytes())[..24])
}

/// What `got` says, decrypted by `browser`: its `kind` and `session`.
pub fn kind_and_session(got: &Got, browser: &TestBrowser) -> (String, String) {
    let payload = got.payload(browser);
    (
        payload["kind"].as_str().unwrap().to_string(),
        payload["session"].as_str().unwrap().to_string(),
    )
}
