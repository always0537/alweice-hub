//! `/api/events` over a real WebSocket: the checks before the upgrade, `hello`, the events,
//! the replay and `resync`, and closing a client that falls behind. Every agent runs on the
//! script driver (`TestCore::session_script`).

#![cfg(feature = "test-hooks")]

mod common;

use std::net::TcpStream;
use std::time::{Duration, Instant};

use common::live::*;
use common::{JSON, TestCore};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

type Socket = WebSocket<TcpStream>;

/// Upgrades `/api/events?<query>` with these headers added (a `Host` here replaces the right
/// one). The answer's status and body when the server refused.
fn try_connect(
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

/// Connects with the CLI's token.
fn connect(c: &TestCore, query: &str) -> Socket {
    try_connect(c, query, &[("Authorization", &c.bearer())]).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The next message; pings and pongs are skipped.
fn next(socket: &mut Socket) -> Value {
    loop {
        match socket.read().unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// The messages up to and including the first of `kind`.
fn until_kind(socket: &mut Socket, kind: &str) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(socket);
        let done = event["type"] == kind;
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// Reads until the server closes; the close code.
fn close_code(socket: &mut Socket) -> u16 {
    loop {
        match socket.read() {
            Ok(Message::Close(frame)) => return frame.map_or(0, |f| f.code.into()),
            Ok(_) => {}
            Err(e) => panic!("no close frame: {e}"),
        }
    }
}

fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["type"].as_str().unwrap()).collect()
}

/// Signs in with the password; the `Cookie` header value.
fn sign_in(c: &TestCore) -> String {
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

fn origin(c: &TestCore) -> String {
    format!("http://127.0.0.1:{}", c.port)
}

fn run_of(c: &TestCore) -> String {
    get(c, "/api/sessions").json()["run"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn events_parameters() {
    let c = core();
    let r = c.req(
        "GET",
        "/api/events?since=0",
        &[("Authorization", &c.bearer())],
        None,
    );
    assert_error(&r, 400, "BAD_REQUEST", "Connect with a WebSocket.");
    for query in ["", "run=x", "since=abc", "since=-1", "since=", "since=1.5"] {
        let auth = c.bearer();
        let (status, body) = try_connect(&c, query, &[("Authorization", &auth)]).unwrap_err();
        assert_eq!(status, 400, "{query}: {body}");
        let error: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            error,
            json!({"error": {"code": "BAD_REQUEST", "message": "\"since\" must be a number."}}),
            "{query}"
        );
    }
    let mut socket = connect(&c, "since=0");
    assert_eq!(next(&mut socket)["type"], "hello");
}

#[test]
fn events_need_sign_in_and_the_right_host() {
    let c = core();
    let (status, body) = try_connect(&c, "since=0", &[]).unwrap_err();
    assert_eq!(status, 401, "{body}");
    assert!(body.contains("UNAUTHORIZED"), "{body}");

    let auth = c.bearer();
    let (status, body) = try_connect(
        &c,
        "since=0",
        &[("Authorization", &auth), ("Host", "evil.example")],
    )
    .unwrap_err();
    assert_eq!(status, 421, "{body}");
    assert!(body.contains("BAD_HOST"), "{body}");

    // A browser: the cookie and the core's own origin.
    let cookie = sign_in(&c);
    let origin = origin(&c);
    let mut socket = try_connect(&c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    // The CLI: the token, no origin.
    let mut socket = connect(&c, "since=0");
    assert_eq!(next(&mut socket)["type"], "hello");
}

#[test]
fn events_stream_and_replay() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let run = run_of(&c);
    let mut socket = connect(&c, "since=0");
    assert_eq!(
        next(&mut socket),
        json!({"machine": "local", "seq": 0, "type": "hello", "session": null,
               "data": {"run": run}})
    );

    let session = create(&c, &agent, "hi");
    let events = until_kind(&mut socket, "session.turn_started");
    assert_eq!(
        kinds(&events),
        [
            "session.added",
            "session.state",
            "session.prompt_queued",
            "session.user_message",
            "session.turn_started"
        ]
    );
    let mut seq = 0;
    for e in &events {
        assert_eq!(e["machine"], "local", "{e}");
        assert_eq!(e["session"], session["id"], "{e}");
        let this = e["seq"].as_u64().unwrap();
        assert!(this > seq, "{e}");
        seq = this;
    }
    assert_eq!(events[0]["data"], session);

    // Back from where it left off: the events again, from the first one.
    let first = events[0]["seq"].as_u64().unwrap();
    let mut again = connect(&c, &format!("since={}&run={run}", first - 1));
    assert_eq!(next(&mut again)["type"], "hello");
    let replayed: Vec<Value> = (0..events.len()).map(|_| next(&mut again)).collect();
    assert_eq!(replayed, events);

    // Another run's position cannot be followed.
    let mut other = connect(&c, &format!("since={first}&run=wrong"));
    assert_eq!(next(&mut other)["type"], "hello");
    let resync = next(&mut other);
    assert_eq!(resync["type"], "resync", "{resync}");
    assert_eq!(resync["session"], Value::Null);
}

#[test]
fn client_messages_are_ignored() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let mut socket = connect(&c, "since=0");
    assert_eq!(next(&mut socket)["type"], "hello");
    for text in ["hello", "{\"type\":\"prompt\"}", ""] {
        socket.send(Message::Text(text.into())).unwrap();
    }
    socket.send(Message::Binary(vec![1, 2, 3].into())).unwrap();
    let session = create(&c, &agent, "hi");
    // Nothing answered them: the next message is the new session's.
    let added = next(&mut socket);
    assert_eq!(added["type"], "session.added", "{added}");
    assert_eq!(added["session"], session["id"]);
    until_kind(&mut socket, "session.turn_started");
}

#[test]
fn lagging_sockets_are_closed() {
    let c = core_with(|c| c.events_capacity = Some(8));
    let agent = add_agent(&c, None, "Work");
    // About 8 MB of text in one turn: far more than the sockets hold while nobody reads.
    let delta = "x".repeat(4000);
    let mut steps: Vec<Value> = (0..2000)
        .map(|_| ev("text", json!({"messageId": "m1", "delta": delta})))
        .collect();
    steps.push(turn_done());
    write_script(&c, live(json!({}), on_prompt(Value::Array(steps))));

    let mut socket = connect(&c, "since=0");
    assert_eq!(next(&mut socket)["type"], "hello");
    let session = create(&c, &agent, "hi");
    let id = session["id"].as_str().unwrap();
    // Not read until the turn is over.
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let view = items(&c, id);
        let answered = view["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "assistant");
        if answered && view["turnRunning"] == false {
            break;
        }
        assert!(Instant::now() < deadline, "the turn did not end");
        std::thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(close_code(&mut socket), 1001);
}
