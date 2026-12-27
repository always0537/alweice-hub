//! Reading Claude's quota against a local HTTP server: never the real endpoint, never the
//! user's own credentials.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use hub_agent_base::AgentEnv;
use hub_agent_base::quota::{
    ExtraUsage, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow,
};
use serde_json::{Value, json};

use super::{CLAUDE_QUOTA, USAGE_URL, credentials, read_with, retry_after_seconds};

/// A token no real account has; long enough that `mask` would hide it.
const TOKEN: &str = "test-token-not-real-0123456789abcdef";
/// 2026-12-11T05:00:00Z in milliseconds, the "now" of these tests.
const NOW_MS: i64 = 1_796_965_200_000;
const SHORT: Duration = Duration::from_secs(5);

fn fixture() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude/oauth_usage.json");
    std::fs::read_to_string(path).unwrap()
}

fn w(id: &str, label: &str, used_bp: u64, resets_at: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: label.to_string(),
        used_bp,
        resets_at,
    }
}

/// The recorded answer's extra usage.
const EXTRA: Option<ExtraUsage> = Some(ExtraUsage {
    available: true,
    spending_until: None,
});

fn main_group(windows: Vec<QuotaWindow>) -> Quota {
    Quota {
        extra: EXTRA,
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows,
        }],
    }
}

fn unavailable(message: &str) -> QuotaError {
    QuotaError::unavailable(message)
}

/// What one request to [`Server`] was.
#[derive(Debug, Clone)]
struct Request {
    line: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// What [`Server`] answers every request with.
#[derive(Clone)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    /// How long to wait before answering.
    delay: Duration,
}

impl Reply {
    fn new(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: body.to_string(),
            delay: Duration::ZERO,
        }
    }

    fn header(mut self, name: &str, value: &str) -> Reply {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

/// A local HTTP server on a free port that answers every request with one [`Reply`] and
/// records what it was asked. Its thread ends with the test process.
struct Server {
    url: String,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    fn start(reply: Reply) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (c, r) = (connections.clone(), requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                c.fetch_add(1, Ordering::SeqCst);
                let (r, reply) = (r.clone(), reply.clone());
                std::thread::spawn(move || answer(stream, &reply, &r));
            }
        });
        Server {
            url: format!("http://127.0.0.1:{port}/api/oauth/usage"),
            connections,
            requests,
        }
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

fn answer(mut stream: TcpStream, reply: &Reply, requests: &Mutex<Vec<Request>>) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or("").to_string();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .collect();
    requests.lock().unwrap().push(Request { line, headers });
    std::thread::sleep(reply.delay);
    let mut out = format!(
        "HTTP/1.1 {} Reply\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (name, value) in &reply.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(&reply.body);
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.flush();
}

/// An account folder whose `.credentials.json` is `content`.
fn account(content: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let account = dir.path().join(".claude-test");
    std::fs::create_dir(&account).unwrap();
    std::fs::write(account.join(".credentials.json"), content).unwrap();
    (dir, account)
}

fn credentials_json(expires_at: Option<i64>) -> String {
    let mut oauth = json!({"accessToken": TOKEN, "refreshToken": "not-real", "scopes": []});
    if let Some(at) = expires_at {
        oauth["expiresAt"] = json!(at);
    }
    json!({"claudeAiOauth": oauth}).to_string()
}

/// The bytes and modification time of a file, to check it was not written.
fn snapshot(path: &Path) -> (Vec<u8>, SystemTime) {
    (
        std::fs::read(path).unwrap(),
        std::fs::metadata(path).unwrap().modified().unwrap(),
    )
}

/// `read_with` against `server` with a valid token, checking the credentials stay untouched.
fn read_from(server: &Server) -> Result<Quota, QuotaError> {
    let (_dir, account) = account(&credentials_json(Some(NOW_MS + 3_600_000)));
    let file = account.join(".credentials.json");
    let before = snapshot(&file);
    let result = read_with(&account, NOW_MS, &server.url, SHORT, SHORT);
    assert_eq!(snapshot(&file), before, "the credentials were written");
    result
}

fn read_body(status: u16, body: &str) -> Result<Quota, QuotaError> {
    read_from(&Server::start(Reply::new(status, body)))
}

/// The recorded fixture with `change` applied to it.
fn fixture_with(change: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = serde_json::from_str(&fixture()).unwrap();
    change(&mut value);
    value.to_string()
}

#[test]
fn usage_endpoint_maps_to_quota() {
    assert_eq!(
        read_body(200, &fixture()),
        Ok(main_group(vec![
            w("5h", "5h", 2010, Some(1796979600)),
            w("7d", "7d", 8680, Some(1797109200)),
            w("model:Fable", "Fable", 0, Some(1797109200)),
        ]))
    );
}

#[test]
fn usage_request_headers() {
    let server = Server::start(Reply::new(200, &fixture()));
    read_from(&server).unwrap();
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.line, "GET /api/oauth/usage HTTP/1.1");
    assert_eq!(
        request.header("Authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(request.header("anthropic-beta"), Some("oauth-2025-04-20"));
    assert_eq!(
        request.header("User-Agent"),
        Some(concat!("alweice-hub/", env!("CARGO_PKG_VERSION")))
    );
}

#[test]
fn usage_response_variants() {
    let fable = w("model:Fable", "Fable", 0, Some(1797109200));
    let five = w("5h", "5h", 2010, Some(1796979600));
    let seven = w("7d", "7d", 8680, Some(1797109200));

    // No 5h window.
    let body = fixture_with(|v| v["five_hour"] = Value::Null);
    assert_eq!(
        read_body(200, &body),
        Ok(main_group(vec![seven.clone(), fable.clone()]))
    );

    // Only the model's window.
    let body = fixture_with(|v| {
        v["five_hour"] = Value::Null;
        v["seven_day"] = Value::Null;
    });
    assert_eq!(read_body(200, &body), Ok(main_group(vec![fable.clone()])));

    // No window at all.
    let body = fixture_with(|v| {
        v["five_hour"] = Value::Null;
        v["seven_day"] = Value::Null;
        v["limits"] = json!([v["limits"][0].clone(), v["limits"][1].clone()]);
    });
    assert_eq!(
        read_body(200, &body),
        Ok(Quota {
            extra: EXTRA,
            groups: Vec::new()
        })
    );

    // Extra usage: off, used up, or not told.
    for (change, available) in [
        (json!({"is_enabled": false}), Some(false)),
        (json!({"spend_limit_reached": true}), Some(false)),
        (json!({"is_enabled": null}), None),
    ] {
        let body = fixture_with(|v| {
            for (key, value) in change.as_object().unwrap() {
                v["extra_usage"][key] = value.clone();
            }
        });
        let extra = read_body(200, &body).unwrap().extra;
        assert_eq!(extra.map(|e| e.available), available, "{change}");
    }

    // No precise share: the rounded one.
    let body = fixture_with(|v| {
        v["five_hour"]
            .as_object_mut()
            .unwrap()
            .remove("utilization_precise");
        v["limits"] = Value::Null;
    });
    assert_eq!(
        read_body(200, &body),
        Ok(main_group(vec![
            w("5h", "5h", 2100, Some(1796979600)),
            seven.clone()
        ]))
    );

    // No limits, or null.
    for limits in [None, Some(Value::Null)] {
        let body = fixture_with(|v| match limits {
            None => {
                v.as_object_mut().unwrap().remove("limits");
            }
            Some(null) => v["limits"] = null,
        });
        assert_eq!(
            read_body(200, &body),
            Ok(main_group(vec![five.clone(), seven.clone()]))
        );
    }

    // Two models, in the array's order; others skipped.
    let body = fixture_with(|v| {
        let scoped = |name: Value, percent: f64| {
            json!({"kind": "weekly_scoped", "percent": 1, "percent_precise": percent,
                   "resets_at": "2026-12-12T21:00:00+00:00",
                   "scope": {"model": {"id": null, "display_name": name}}})
        };
        v["limits"] = json!([
            scoped(json!("Fable"), 1.25),
            scoped(json!(""), 5.0),
            scoped(Value::Null, 5.0),
            {"kind": "weekly_all", "percent": 87, "scope": {"model": {"display_name": "All"}}},
            scoped(json!("Opus"), 50.0),
        ]);
    });
    assert_eq!(
        read_body(200, &body),
        Ok(main_group(vec![
            five.clone(),
            seven.clone(),
            w("model:Fable", "Fable", 125, Some(1797109200)),
            w("model:Opus", "Opus", 5000, Some(1797109200)),
        ]))
    );

    // No reset time; fields it does not know.
    let body = fixture_with(|v| {
        v["five_hour"]["resets_at"] = Value::Null;
        v["seven_day"].as_object_mut().unwrap().remove("resets_at");
        v["limits"] = Value::Null;
        v["something_new"] = json!({"a": [1, 2]});
        v["five_hour"]["also_new"] = json!(true);
    });
    assert_eq!(
        read_body(200, &body),
        Ok(main_group(vec![
            w("5h", "5h", 2010, None),
            w("7d", "7d", 8680, None)
        ]))
    );
}

#[test]
fn usage_response_mismatch() {
    let unexpected = Err(unavailable("unexpected usage response"));
    let bodies = [
        "not json".to_string(),
        "[1, 2]".to_string(),
        fixture_with(|v| v["five_hour"] = json!({"resets_at": null})),
        fixture_with(|v| v["five_hour"] = json!({"utilization": "21"})),
        fixture_with(|v| v["five_hour"]["utilization_precise"] = json!("20.1")),
        fixture_with(|v| v["five_hour"]["utilization_precise"] = json!(-1.0)),
        fixture_with(|v| v["five_hour"] = json!(21)),
        fixture_with(|v| v["seven_day"]["resets_at"] = json!("tomorrow")),
        fixture_with(|v| v["seven_day"]["resets_at"] = json!(1797109200)),
        fixture_with(|v| {
            let fable = v["limits"][2].as_object_mut().unwrap();
            fable.remove("percent");
            fable.remove("percent_precise");
        }),
        fixture_with(|v| v["limits"][2]["percent_precise"] = json!("0")),
        fixture_with(|v| v["limits"] = json!({"kind": "weekly_scoped"})),
    ];
    for body in bodies {
        assert_eq!(read_body(200, &body), unexpected, "{body}");
    }
}

#[test]
fn usage_status_codes() {
    assert_eq!(read_body(401, "{}"), Err(QuotaError::NotSignedIn));
    assert_eq!(
        read_body(
            403,
            r#"{"error":{"message":"OAuth token does not meet scope requirement user:profile"}}"#
        ),
        Err(unavailable("token lacks the user:profile scope"))
    );
    assert_eq!(
        read_body(403, r#"{"error":{"message":"forbidden"}}"#),
        Err(QuotaError::NotSignedIn)
    );
    let limited = |retry_after| QuotaError::Unavailable {
        message: "rate limited".to_string(),
        retry_after,
    };
    let server = Server::start(Reply::new(429, "{}").header("Retry-After", "120"));
    assert_eq!(read_from(&server), Err(limited(Some(120))));
    assert_eq!(read_body(429, "{}"), Err(limited(None)));
    let server =
        Server::start(Reply::new(429, "{}").header("Retry-After", "Wed, 21 Oct 2026 07:28:00 GMT"));
    assert_eq!(read_from(&server), Err(limited(None)));
    assert_eq!(read_body(500, "oops"), Err(unavailable("HTTP 500")));
}

#[test]
fn usage_network_errors() {
    // A port nobody listens on.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let (_dir, account) = account(&credentials_json(None));
    let file = account.join(".credentials.json");
    let before = snapshot(&file);
    let url = format!("http://127.0.0.1:{port}/api/oauth/usage");
    match read_with(&account, NOW_MS, &url, SHORT, SHORT) {
        Err(QuotaError::Unavailable { message, .. }) => {
            assert!(!message.is_empty());
            assert!(!message.contains(TOKEN), "the token is in the message");
        }
        other => panic!("{other:?}"),
    }

    // A server that does not answer within the whole time allowed.
    let mut reply = Reply::new(200, &fixture());
    reply.delay = Duration::from_secs(2);
    let server = Server::start(reply);
    let started = Instant::now();
    let result = read_with(
        &account,
        NOW_MS,
        &server.url,
        Duration::from_secs(1),
        Duration::from_secs(1),
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    match result {
        Err(QuotaError::Unavailable { message, .. }) => {
            assert!(!message.is_empty());
            assert!(!message.contains(TOKEN), "the token is in the message");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(snapshot(&file), before, "the credentials were written");
}

#[test]
fn credentials_rules() {
    let server = Server::start(Reply::new(200, &fixture()));
    let unreadable = Err(unavailable("credentials unreadable"));

    // No file.
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read_with(dir.path(), NOW_MS, &server.url, SHORT, SHORT),
        Err(QuotaError::Stale)
    );

    // Broken files: unavailable, nothing asked.
    for content in [
        "".to_string(),
        "{\"claudeAiOauth\": {".to_string(),
        "[1]".to_string(),
        json!({"other": {}}).to_string(),
        json!({"claudeAiOauth": {"accessToken": ""}}).to_string(),
        json!({"claudeAiOauth": {"accessToken": 42}}).to_string(),
        json!({"claudeAiOauth": {"expiresAt": NOW_MS + 1000}}).to_string(),
    ] {
        let (_dir, account) = account(&content);
        let file = account.join(".credentials.json");
        let before = snapshot(&file);
        assert_eq!(
            read_with(&account, NOW_MS, &server.url, SHORT, SHORT),
            unreadable,
            "{content}"
        );
        assert_eq!(snapshot(&file), before);
    }

    // Expired: stale, nothing asked.
    let (_dir, expired) = account(&credentials_json(Some(NOW_MS - 1)));
    let file = expired.join(".credentials.json");
    let before = snapshot(&file);
    assert_eq!(
        read_with(&expired, NOW_MS, &server.url, SHORT, SHORT),
        Err(QuotaError::Stale)
    );
    assert_eq!(snapshot(&file), before);
    assert_eq!(server.connections(), 0, "a request was made");

    // Not expired, or no expiry: asked.
    let (_dir, fresh) = account(&credentials_json(Some(NOW_MS + 1)));
    assert!(read_with(&fresh, NOW_MS, &server.url, SHORT, SHORT).is_ok());
    assert_eq!(server.connections(), 1);
    let (_dir, no_expiry) = account(&credentials_json(None));
    assert!(read_with(&no_expiry, NOW_MS, &server.url, SHORT, SHORT).is_ok());
    assert_eq!(server.connections(), 2);

    // A fractional expiry counts as a number.
    let (_dir, fractional) = account(
        &json!({"claudeAiOauth": {"accessToken": TOKEN, "expiresAt": (NOW_MS - 10) as f64 + 0.5}})
            .to_string(),
    );
    assert_eq!(credentials(&fractional, NOW_MS), Err(QuotaError::Stale));
}

#[tokio::test]
async fn read_uses_the_agent_folder() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".claude")).unwrap();
    let other = home.path().join(".claude-other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join(".credentials.json"), "").unwrap();
    let probe = home.path().join("quota-probe");
    let env = AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    assert_eq!(
        CLAUDE_QUOTA.read(&env, Some(&other), &probe).await,
        Err(unavailable("credentials unreadable"))
    );
    assert_eq!(
        CLAUDE_QUOTA.read(&env, None, &probe).await,
        Err(QuotaError::Stale)
    );
}

#[test]
fn usage_url_is_fixed() {
    assert_eq!(USAGE_URL, "https://api.anthropic.com/api/oauth/usage");
}

#[test]
fn retry_after_is_trimmed_and_whole_seconds() {
    assert_eq!(retry_after_seconds("120"), Some(120));
    assert_eq!(retry_after_seconds(" 120 "), Some(120));
    assert_eq!(retry_after_seconds("1.5"), None);
    assert_eq!(retry_after_seconds("-5"), None);
    assert_eq!(retry_after_seconds(""), None);
    assert_eq!(retry_after_seconds("Wed, 21 Oct 2026 07:28:00 GMT"), None);
}
