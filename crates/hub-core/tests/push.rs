//! Web Push (PRD-25) over real HTTP: the VAPID key, a browser's subscription and the test
//! notification (I1–I3), the device list's `notifications` (I4), and the notifier pushing
//! needs you, done and failed (I6, I9). The push services are fakes on 127.0.0.1 (test builds take `http://`
//! there); the browsers are `hub_core::push_testing::TestBrowser`, which decrypts what the core
//! sends. "Nothing was sent" is shown with a separator: after what must send nothing, something
//! that sends, and that is the next request the service gets.

#![cfg(feature = "test-hooks")]

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::live::{
    self, PASSWORD, add_agent, assert_error, create, ev, list, on_prompt, request, turn_done,
    wait_until, write_script,
};
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::push_testing::TestBrowser;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// How long a test waits for the push service to get a request.
const WAIT: Duration = Duration::from_secs(20);

/// A request a fake push service got.
#[derive(Debug)]
struct Got {
    /// The last part of the endpoint's path: which subscription it was for.
    name: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// When it came in; its answer goes out no sooner than its delay after that.
    at: Instant,
}

impl Got {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The payload, decrypted by `browser`, as JSON.
    fn payload(&self, browser: &TestBrowser) -> Value {
        let plain = browser.decrypt(&self.body).unwrap();
        serde_json::from_slice(&plain).unwrap()
    }
}

/// How a fake push service answers one subscription: this status, after this long.
#[derive(Debug, Clone, Copy)]
struct Answer {
    status: u16,
    delay: Duration,
}

/// A push service on 127.0.0.1. Every endpoint `…/push/<name>` is a subscription; each gets
/// `201` at once unless [`PushService::answer`] said otherwise. Each connection is served on
/// its own thread, so a slow answer holds up no other.
struct PushService {
    base: String,
    got: Receiver<Got>,
    answers: Arc<Mutex<HashMap<String, Answer>>>,
}

impl PushService {
    fn start() -> PushService {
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

    fn endpoint(&self, name: &str) -> String {
        format!("{}/push/{name}", self.base)
    }

    /// Answers `name`'s requests with `status` after `delay`.
    fn answer(&self, name: &str, status: u16, delay: Duration) {
        self.answers
            .lock()
            .unwrap()
            .insert(name.to_string(), Answer { status, delay });
    }

    /// The next request that came in; fails the test when none comes.
    fn next(&self) -> Got {
        self.got.recv_timeout(WAIT).expect("no push came")
    }
}

fn serve_one(stream: TcpStream, sent: &Sender<Got>, answers: &Mutex<HashMap<String, Answer>>) {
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

/// An endpoint on 127.0.0.1 where nothing listens.
fn nobody_listens() -> String {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    format!("http://127.0.0.1:{port}/push/nobody")
}

/// A core with the password set.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

/// A request with the cookie (and the JSON content type for anything but GET).
fn with_cookie(c: &TestCore, method: &str, path: &str, cookie: &str, body: Option<&str>) -> Resp {
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

/// What `PushSubscription.toJSON()` gives for `endpoint` and `browser`'s keys, with `test`
/// when given.
fn sub_body(endpoint: &str, browser: &TestBrowser, test: Option<bool>) -> Value {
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
fn subscribe(c: &TestCore, cookie: &str, body: &Value) -> Resp {
    with_cookie(
        c,
        "PUT",
        "/api/push/subscription",
        cookie,
        Some(&body.to_string()),
    )
}

/// The `id_hash` of the cookie `name=value`.
fn id_hash(cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The rows of `push_subscriptions`: (endpoint, id_hash, gone).
fn rows(c: &TestCore) -> Vec<(String, String, bool)> {
    let db = c.db();
    let mut stmt = db
        .prepare("SELECT endpoint, id_hash, gone FROM push_subscriptions ORDER BY endpoint")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// `GET /api/devices` with the cookie: the list.
fn devices(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = with_cookie(c, "GET", "/api/devices", cookie, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["devices"].as_array().unwrap().clone()
}

/// Whether the device with this cookie has notifications on, as the device list says.
fn notifications(c: &TestCore, cookie: &str) -> bool {
    let list = devices(c, cookie);
    let this = list.iter().find(|d| d["thisDevice"] == true).unwrap();
    this["notifications"].as_bool().unwrap()
}

const NOT_A_SUBSCRIPTION: &str = "That isn't a push subscription.";

#[test]
fn gives_the_vapid_key() {
    let c = core();
    let cookie = sign_in(&c);
    let mut keys = Vec::new();
    for _ in 0..2 {
        let r = with_cookie(&c, "GET", "/api/push/key", &cookie, None);
        assert_eq!(r.status, 200, "{}", r.body);
        let body = r.json();
        assert_eq!(body.as_object().unwrap().len(), 1, "{body}");
        keys.push(body["publicKey"].as_str().unwrap().to_string());
    }
    assert_eq!(keys[0], keys[1]);
    let key = &keys[0];
    assert_eq!(key.len(), 87, "{key}");
    assert!(!key.contains('='), "{key}");
    let point = URL_SAFE_NO_PAD.decode(key).unwrap();
    assert_eq!(point.len(), 65);
    assert_eq!(point[0], 0x04);
}

/// The three routes, each with a body where it takes one.
fn push_routes(endpoint: &str) -> Vec<(&'static str, &'static str, Option<String>)> {
    let browser = TestBrowser::new();
    let body = sub_body(endpoint, &browser, None).to_string();
    vec![
        ("GET", "/api/push/key", None),
        ("PUT", "/api/push/subscription", Some(body)),
        ("DELETE", "/api/push/subscription", None),
    ]
}

#[test]
fn push_routes_need_a_sign_in() {
    let c = core();
    let service = PushService::start();
    for (method, path, body) in push_routes(&service.endpoint("a")) {
        let headers: &[(&str, &str)] = if method == "GET" { &[] } else { &[JSON] };
        let r = c.req(method, path, headers, body.as_deref());
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    }
    assert!(rows(&c).is_empty());
}

#[test]
fn push_routes_are_browser_only() {
    let c = core();
    let service = PushService::start();
    let bearer = c.bearer();
    for (method, path, body) in push_routes(&service.endpoint("a")) {
        let r = c.req(
            method,
            path,
            &[("Authorization", &bearer), JSON],
            body.as_deref(),
        );
        assert_error(
            &r,
            403,
            "BROWSER_ONLY",
            "This is only for a signed-in browser.",
        );
    }
    assert!(rows(&c).is_empty());
}

#[test]
fn a_locked_device_cannot_subscribe() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let r = with_cookie(&c, "POST", "/api/lock", &cookie, Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body) in push_routes(&service.endpoint("a")) {
        let r = with_cookie(&c, method, path, &cookie, body.as_deref());
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
    assert!(rows(&c).is_empty());
}

#[test]
fn saves_a_subscription_quietly() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let endpoint = service.endpoint("a");

    let r = subscribe(&c, &cookie, &sub_body(&endpoint, &browser, None));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    // As a browser's `toJSON()` gives it, with `expirationTime`.
    let mut body = sub_body(&endpoint, &browser, Some(false));
    body["expirationTime"] = Value::Null;
    let r = subscribe(&c, &cookie, &body);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(rows(&c), [(endpoint.clone(), id_hash(&cookie), false)]);

    // The separator: the next request the service gets is this test notification.
    let r = subscribe(&c, &cookie, &sub_body(&endpoint, &browser, Some(true)));
    assert_eq!(r.status, 204, "{}", r.body);
    let got = service.next();
    assert_eq!(got.payload(&browser)["kind"], "test");
    assert!(service.got.try_recv().is_err());
}

#[test]
fn a_test_notification_on_turning_on() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let endpoint = service.endpoint("a");
    let r = subscribe(&c, &cookie, &sub_body(&endpoint, &browser, Some(true)));
    assert_eq!(r.status, 204, "{}", r.body);
    // The core answered after the push service did: the request is in.
    let got = service.got.try_recv().expect("the test notification");
    assert_eq!(got.name, "a");
    assert_eq!(
        got.payload(&browser),
        json!({"v": 1, "kind": "test", "session": null, "title": ""})
    );
    assert_eq!(got.header("Topic"), None);
    assert_eq!(got.header("TTL"), Some("86400"));
    assert_eq!(got.header("Urgency"), Some("high"));
    assert!(service.got.try_recv().is_err());
    assert_eq!(rows(&c), [(endpoint, id_hash(&cookie), false)]);
}

#[test]
fn refuses_what_is_not_a_subscription() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let good = sub_body(&service.endpoint("a"), &browser, None);
    let with = |key: &str, value: Value| {
        let mut body = good.clone();
        body[key] = value;
        body.to_string()
    };
    let with_key = |key: &str, value: Value| {
        let mut body = good.clone();
        body["keys"][key] = value;
        body.to_string()
    };
    let without = |key: &str| {
        let mut body = good.clone();
        body.as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let without_key = |key: &str| {
        let mut body = good.clone();
        body["keys"].as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let bodies = [
        "not json".to_string(),
        "[]".to_string(),
        "\"a string\"".to_string(),
        without("endpoint"),
        without("keys"),
        without_key("p256dh"),
        without_key("auth"),
        with("endpoint", json!(42)),
        with("keys", json!("keys")),
        with_key("p256dh", json!(42)),
        with_key("p256dh", json!(URL_SAFE_NO_PAD.encode([4u8; 64]))),
        with_key("auth", json!("not base64url!")),
        with_key("auth", json!(URL_SAFE_NO_PAD.encode([1u8; 15]))),
        with("endpoint", json!("ftp://127.0.0.1/push/a")),
        with("endpoint", json!("not a url")),
        with("test", json!("yes")),
        with("test", json!(1)),
    ];
    for body in &bodies {
        let r = with_cookie(&c, "PUT", "/api/push/subscription", &cookie, Some(body));
        assert_error(&r, 400, "BAD_REQUEST", NOT_A_SUBSCRIPTION);
    }
    assert!(rows(&c).is_empty());

    // Keys with the `=` padding of plain base64url are taken.
    let mut padded = good.clone();
    padded["keys"]["auth"] = json!(format!("{}==", browser.auth_b64()));
    let r = subscribe(&c, &cookie, &padded);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(rows(&c).len(), 1);
}

#[test]
fn refuses_unknown_push_services() {
    let c = core();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    for test in [None, Some(true)] {
        let body = sub_body("https://evil.example/push/1", &browser, test);
        let r = subscribe(&c, &cookie, &body);
        assert_error(
            &r,
            400,
            "PUSH_SERVICE_UNKNOWN",
            "This browser's push service isn't supported.",
        );
    }
    assert!(rows(&c).is_empty());
}

#[test]
fn a_failed_test_keeps_the_subscription() {
    let c = core();
    let service = PushService::start();
    service.answer("a", 500, Duration::ZERO);
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    for endpoint in [service.endpoint("a"), nobody_listens()] {
        let r = subscribe(&c, &cookie, &sub_body(&endpoint, &browser, Some(true)));
        assert_error(
            &r,
            502,
            "PUSH_SEND_FAILED",
            "Couldn't reach the push service.",
        );
        assert_eq!(rows(&c), [(endpoint, id_hash(&cookie), false)]);
        assert!(notifications(&c, &cookie));
    }
}

#[test]
fn a_gone_subscription_is_refused() {
    let c = core();
    let service = PushService::start();
    service.answer("a", 410, Duration::ZERO);
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let endpoint = service.endpoint("a");
    for test in [true, false] {
        let r = subscribe(&c, &cookie, &sub_body(&endpoint, &browser, Some(test)));
        assert_error(
            &r,
            400,
            "PUSH_SUBSCRIPTION_GONE",
            "The browser's subscription is no longer valid.",
        );
        assert!(!notifications(&c, &cookie));
    }
    // Only the first one reached the push service.
    service.next();
    assert!(service.got.try_recv().is_err());
}

#[test]
fn an_endpoint_moves_to_the_new_sign_in() {
    let c = core();
    let service = PushService::start();
    let (a, b) = (sign_in(&c), sign_in(&c));
    let browser = TestBrowser::new();
    let endpoint = service.endpoint("a");
    for cookie in [&a, &b] {
        let r = subscribe(&c, cookie, &sub_body(&endpoint, &browser, None));
        assert_eq!(r.status, 204, "{}", r.body);
    }
    assert!(!notifications(&c, &a));
    assert!(notifications(&c, &b));
    assert_eq!(rows(&c), [(endpoint, id_hash(&b), false)]);
}

#[test]
fn turns_off() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let r = subscribe(
        &c,
        &cookie,
        &sub_body(&service.endpoint("a"), &browser, None),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    assert!(notifications(&c, &cookie));
    for _ in 0..2 {
        let r = with_cookie(&c, "DELETE", "/api/push/subscription", &cookie, None);
        assert_eq!(r.status, 204, "{}", r.body);
        assert_eq!(r.body, "");
        assert!(!notifications(&c, &cookie));
    }
    assert!(rows(&c).is_empty());
}

/// `devices` without the `notifications` key of each.
fn without_notifications(list: &[Value]) -> Vec<Value> {
    list.iter()
        .map(|d| {
            let mut d = d.clone();
            d.as_object_mut().unwrap().remove("notifications");
            d
        })
        .collect()
}

#[test]
fn the_device_list_says_who_has_notifications() {
    let c = core();
    let service = PushService::start();
    let (a, b) = (sign_in(&c), sign_in(&c));
    let before = devices(&c, &a);
    assert_eq!(before.len(), 2);
    assert!(
        before.iter().all(|d| d["notifications"] == false),
        "{before:?}"
    );

    let browser = TestBrowser::new();
    let r = subscribe(&c, &a, &sub_body(&service.endpoint("a"), &browser, None));
    assert_eq!(r.status, 204, "{}", r.body);
    let after = devices(&c, &a);
    // This device (A) first, as before; only `notifications` changed.
    assert_eq!(after[0]["thisDevice"], true);
    assert_eq!(after[0]["notifications"], true);
    assert_eq!(after[1]["notifications"], false);
    assert_eq!(
        without_notifications(&after),
        without_notifications(&before)
    );
    assert!(notifications(&c, &a));
    assert!(!notifications(&c, &b));

    // A rename answers with the device as the list shows it.
    for (cookie, on) in [(&a, true), (&b, false)] {
        let this = devices(&c, cookie)
            .into_iter()
            .find(|d| d["thisDevice"] == true)
            .unwrap();
        let path = format!("/api/devices/{}", this["id"].as_str().unwrap());
        let r = with_cookie(&c, "PATCH", &path, &a, Some(r#"{"name":"Renamed"}"#));
        assert_eq!(r.status, 200, "{}", r.body);
        let renamed = r.json();
        assert_eq!(renamed["notifications"], on, "{renamed}");
        assert_eq!(renamed["name"], "Renamed");
    }
}

/// A script whose sessions each get a new agent id; prompts make turns with `steps`.
fn new_ids(steps: Value) -> Value {
    live::live(json!({"agentSessionId": null}), on_prompt(steps))
}

/// Signs a browser in and turns its notifications on, at the push service's `name`.
fn turned_on(c: &TestCore, service: &PushService, name: &str) -> (String, TestBrowser) {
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

/// Starts a session whose turn makes `steps`; its id.
fn session(c: &TestCore, agent: &str, steps: Value) -> String {
    write_script(c, new_ids(steps));
    create(c, agent, "Fix login bug")["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Starts a session whose turn ends well; its id.
fn done_session(c: &TestCore, agent: &str) -> String {
    session(c, agent, json!([turn_done()]))
}

/// The title `GET /api/sessions` lists for session `id`.
fn listed_title(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))["title"]
        .clone()
}

/// The `Topic` of session `id`'s pushes.
fn topic(id: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(id.as_bytes())[..24])
}

/// What `got` says, decrypted by `browser`: its `kind` and `session`.
fn kind_and_session(got: &Got, browser: &TestBrowser) -> (String, String) {
    let payload = got.payload(browser);
    (
        payload["kind"].as_str().unwrap().to_string(),
        payload["session"].as_str().unwrap().to_string(),
    )
}

#[test]
fn a_done_conversation_is_pushed() {
    let c = live::core();
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let id = done_session(&c, &agent);
    let got = service.next();
    assert_eq!(got.name, "a");
    assert_eq!(
        got.payload(&browser),
        json!({"v": 1, "kind": "done", "session": id, "title": listed_title(&c, &id)})
    );
    let expected = topic(&id);
    assert_eq!(expected.len(), 32);
    assert_eq!(got.header("Topic"), Some(expected.as_str()));
    assert_eq!(got.header("TTL"), Some("86400"));
    assert_eq!(got.header("Urgency"), Some("high"));
    assert_eq!(got.header("Content-Encoding"), Some("aes128gcm"));
}

#[test]
fn needs_you_is_pushed() {
    let c = live::core();
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let id = session(&c, &agent, json!([request("r1")]));
    let got = service.next();
    assert_eq!(
        kind_and_session(&got, &browser),
        ("needs_you".to_string(), id.clone())
    );
    assert_eq!(got.header("Topic"), Some(topic(&id).as_str()));
}

#[test]
fn failed_is_pushed() {
    let c = live::core();
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let error = ev("turn_ended", json!({"reason": "error", "message": "boom"}));
    let id = session(&c, &agent, json!([error]));
    let got = service.next();
    assert_eq!(kind_and_session(&got, &browser), ("failed".to_string(), id));
}

#[test]
fn every_device_gets_one() {
    let c = live::core();
    let service = PushService::start();
    let (_, a) = turned_on(&c, &service, "a");
    let (_, b) = turned_on(&c, &service, "b");
    let agent = add_agent(&c, None, "Work");
    let id = done_session(&c, &agent);
    let mut got = [service.next(), service.next()];
    got.sort_by(|x, y| x.name.cmp(&y.name));
    assert_eq!(got[0].name, "a");
    assert_eq!(got[1].name, "b");
    let done = ("done".to_string(), id.clone());
    assert_eq!(kind_and_session(&got[0], &a), done);
    assert_eq!(kind_and_session(&got[1], &b), done);

    // One each: the next event's two are the next two requests.
    let next = done_session(&c, &agent);
    for _ in 0..2 {
        let got = service.next();
        let browser = if got.name == "a" { &a } else { &b };
        assert_eq!(kind_and_session(&got, browser).1, next);
    }
}

#[test]
fn a_slow_service_does_not_hold_others() {
    let c = live::core();
    let service = PushService::start();
    let delay = Duration::from_secs(3);
    service.answer("a", 201, delay);
    // `a` comes first in the list of subscriptions (they are in endpoint order).
    turned_on(&c, &service, "a");
    let (_, b) = turned_on(&c, &service, "b");
    let agent = add_agent(&c, None, "Work");
    let id = done_session(&c, &agent);
    let first = service.next();
    let second = service.next();
    let (slow, quick) = if first.name == "a" {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!((slow.name.as_str(), quick.name.as_str()), ("a", "b"));
    assert_eq!(kind_and_session(&quick, &b).1, id);
    // `a`'s answer went out `delay` after its request at the soonest; `b` got its own before.
    assert!(
        quick.at < slow.at + delay,
        "b came {:?} after a",
        quick.at - slow.at
    );
}

#[test]
fn a_signed_out_device_gets_nothing() {
    let c = live::core();
    let service = PushService::start();
    let (a, _) = turned_on(&c, &service, "a");
    let (b_cookie, b) = turned_on(&c, &service, "b");
    let r = with_cookie(&c, "POST", "/api/auth/logout", &a, Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let agent = add_agent(&c, None, "Work");
    for _ in 0..2 {
        let id = done_session(&c, &agent);
        // Only `b`: the next request is its, each time.
        let got = service.next();
        assert_eq!(got.name, "b");
        assert_eq!(kind_and_session(&got, &b).1, id);
    }
    assert_eq!(
        rows(&c),
        [(service.endpoint("b"), id_hash(&b_cookie), false)]
    );
}

#[test]
fn setting_the_password_cuts_everyone_off() {
    let c = live::core();
    let service = PushService::start();
    turned_on(&c, &service, "a");
    turned_on(&c, &service, "b");
    // Every sign-in ends, as `alweice-hub password set` does it, straight in the database.
    c.set_password(PASSWORD);
    let (_, browser) = turned_on(&c, &service, "c");
    let agent = add_agent(&c, None, "Work");
    for _ in 0..2 {
        let id = done_session(&c, &agent);
        let got = service.next();
        assert_eq!(got.name, "c");
        assert_eq!(kind_and_session(&got, &browser).1, id);
    }
    let left: Vec<String> = rows(&c)
        .into_iter()
        .map(|(endpoint, _, _)| endpoint)
        .collect();
    assert_eq!(left, [service.endpoint("c")]);
}

#[test]
fn a_restart_does_not_push_again() {
    let mut c = live::core();
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let before = done_session(&c, &agent);
    assert_eq!(kind_and_session(&service.next(), &browser).1, before);

    // Stopped as the Hub stops, then started again: the subscription is still saved (the
    // device is locked now, which does not stop its notifications).
    c.shutdown_sessions();
    c.restart();
    let after = done_session(&c, &agent);
    let got = service.next();
    assert_eq!(
        kind_and_session(&got, &browser),
        ("done".to_string(), after)
    );
    assert!(service.got.try_recv().is_err());
}

#[test]
fn nothing_to_push_to() {
    let c = live::core();
    let service = PushService::start();
    let agent = add_agent(&c, None, "Work");
    let quiet = done_session(&c, &agent);
    wait_until("the first session done", || {
        list(&c)
            .iter()
            .any(|s| s["id"] == quiet && s["attention"] == "done")
    });
    // The notifier takes the notices in order: once a later one is pushed, it is past this.
    let (_, browser) = turned_on(&c, &service, "a");
    let id = done_session(&c, &agent);
    let got = service.next();
    assert_eq!(kind_and_session(&got, &browser).1, id);
    let log =
        std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default();
    assert!(!log.contains("ERROR"), "{log}");
}
