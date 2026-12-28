//! `PartCore`, with a part made up here.
#![cfg(feature = "testing")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_base::bus::BUFFER;
use hub_base::clock::{Clock, ManualClock};
use hub_base::config::ProxyOrigin;
use hub_base::error::ApiError;
use hub_base::paths::{Limit, PathMatch, PathRule, PathRules};
use hub_base::store::{MIGRATIONS, Migration};
use hub_base::testing::{
    Client, JSON, PASSWORD, PartCore, Resp, START, Socket, assert_error, browser, next, origin,
    read_message, sign_in, try_connect,
};
use hub_base::{API_VERSION, Db, Part, PartEnv};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone, Default)]
struct Hooks {
    note: String,
}

/// What `build` was given.
struct Demo {
    version: String,
    note: String,
    home: Option<PathBuf>,
    proxy_origins: Vec<ProxyOrigin>,
    closing: watch::Receiver<bool>,
}

async fn count(State(db): State<Db>) -> Json<i64> {
    let count = db
        .call(|c| c.query_row("SELECT count(*) FROM demo", [], |r| r.get(0)))
        .await;
    Json(count.unwrap())
}

fn assemble(env: &PartEnv, hooks: Hooks, stops: Arc<AtomicUsize>) -> Part<Demo> {
    let bus = env.bus.clone();
    Part {
        router: Router::new()
            .route(
                "/api/demo/ping",
                get(|| async { Json(json!({"ok": true})) }),
            )
            .route("/api/demo/echo", post(|body: String| async { body }))
            .route("/api/demo/count", get(count))
            // Publishes as many events as the body says.
            .route(
                "/api/demo/publish",
                post(|times: String| async move {
                    for n in 0..times.parse().unwrap() {
                        bus.publish("demo.x", Some("s1"), json!({ "n": n }));
                    }
                }),
            )
            .with_state(env.db.clone()),
        state: Demo {
            version: env.hooks.version().to_string(),
            note: hooks.note,
            home: env.config.home.clone(),
            proxy_origins: env.config.proxy_origins.clone(),
            closing: env.closing.clone(),
        },
        stop: Box::new(move || {
            Box::pin(async move {
                stops.fetch_add(1, Ordering::SeqCst);
            })
        }),
    }
}

/// A core whose own table comes from `sql`; `stops` counts how often its part was stopped.
fn start_with(sql: &'static str, stops: Arc<AtomicUsize>) -> PartCore<Demo, Hooks> {
    let mut echo = PathRule::new(PathMatch::Exact("/api/demo/echo"));
    echo.limit = Some(Limit {
        bytes: 1024,
        forwarded: false,
    });
    let mut migrations = MIGRATIONS.to_vec();
    migrations.push(Migration { number: 1000, sql });
    PartCore::start(
        PathRules::new(vec![echo]),
        migrations,
        Hooks::default(),
        move |env, hooks| {
            let part = assemble(env, hooks, stops.clone());
            Box::pin(async move { Ok(part) })
        },
    )
}

fn start() -> (PartCore<Demo, Hooks>, Arc<AtomicUsize>) {
    let stops = Arc::<AtomicUsize>::default();
    let core = start_with("CREATE TABLE demo (x)", stops.clone());
    (core, stops)
}

fn get_with_token(c: &Client, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

fn assert_refused(r: &Resp, e: ApiError) {
    assert_error(r, e.status.as_u16(), e.code, &e.message);
}

#[test]
fn part_core_serves_the_part_behind_sign_in() {
    let (core, _) = start();
    assert_refused(&core.get("/api/demo/ping"), ApiError::no_password());

    core.set_password(PASSWORD);
    let r = get_with_token(&core, "/api/demo/ping");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"ok": true}));
    assert_refused(&core.get("/api/demo/ping"), ApiError::unauthorized());
}

#[test]
fn part_core_signs_in_with_the_test_password() {
    let (core, _) = start();
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    let r = browser(&core, &cookie, "GET", "/api/demo/ping", None);
    assert_eq!(r.status, 200, "{}", r.body);

    let mut state = browser(&core, &cookie, "GET", "/api/auth/state", None).json();
    let device = state["device"].take();
    assert_eq!(
        state,
        json!({
            "api": API_VERSION,
            "passwordSet": true,
            "signedIn": true,
            "locked": false,
            "lockAfterSecs": 300,
            "device": null,
        })
    );
    assert!(device["id"].is_string(), "{device}");
}

#[test]
fn part_core_applies_the_base_layers() {
    let (core, _) = start();
    core.set_password(PASSWORD);
    let bearer = core.bearer();
    let auth = ("Authorization", bearer.as_str());

    let headers = [auth, ("Host", "evil.example")];
    let r = core.req("GET", "/api/demo/ping", &headers, None);
    assert_refused(&r, ApiError::bad_host());

    let echo = |len: usize| {
        let body = "x".repeat(len);
        core.req("POST", "/api/demo/echo", &[auth, JSON], Some(&body))
    };
    let r = echo(1024);
    assert_eq!((r.status, r.body.len()), (200, 1024));
    assert_refused(&echo(1025), ApiError::payload_too_large());

    for path in ["/api/nope", "/other"] {
        assert_refused(&get_with_token(&core, path), ApiError::not_found());
    }
}

/// Threads share a `TestCore`, so they must be able to share a `PartCore` too.
fn assert_send_sync<T: Send + Sync>(_: &T) {}

/// What holds after either way to restart.
fn assert_restarts(restart: impl FnOnce(&mut PartCore<Demo, Hooks>)) {
    let (mut core, stops) = start();
    core.db()
        .execute("INSERT INTO demo VALUES (1)", [])
        .unwrap();
    let before = core.state().closing.clone();
    assert!(!*before.borrow());

    restart(&mut core);
    assert!(*before.borrow());
    assert!(!*core.state().closing.borrow());
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    let r = get_with_token(&core, "/api/demo/count");
    assert_eq!((r.status, r.json()), (200, json!(1)));
}

#[test]
fn part_core_restarts_on_a_new_port_with_the_same_data() {
    assert_restarts(|core| {
        let port = core.port;
        core.restart();
        assert_ne!(core.port, port);
    });
}

#[test]
fn part_core_restarts_on_the_same_port() {
    assert_restarts(|core| {
        let port = core.port;
        core.restart_on_same_port();
        assert_eq!(core.port, port);
    });
}

#[test]
fn part_core_hands_the_hooks_to_build() {
    let (mut core, _) = start();
    assert_ne!(core.state().version, "9.9.9");
    assert_eq!(core.state().note, "");
    core.base_hooks_mut().version = Some("9.9.9".to_string());
    core.hooks_mut().note = "changed".to_string();
    core.restart();
    assert_eq!(core.state().version, "9.9.9");
    assert_eq!(core.state().note, "changed");
}

#[test]
fn part_core_cleans_up_when_dropped() {
    let (core, stops) = start();
    let dir = core.dir.path().to_path_buf();
    assert!(dir.exists());
    drop(core);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(!dir.exists());
}

#[test]
#[should_panic(expected = "Cannot open the database: near \"NOT\": syntax error")]
fn part_core_panics_with_the_reason() {
    start_with("NOT SQL", Arc::default());
}

#[test]
fn part_core_has_the_members_of_test_core() {
    let (mut core, stops) = start();
    assert_send_sync(&core);

    let dir: &tempfile::TempDir = &core.dir;
    for (folder, name) in [
        (core.home(), "home"),
        (core.bin(), "bin"),
        (core.data_dir(), "data"),
    ] {
        assert_eq!(folder, dir.path().join(name));
        assert!(folder.is_dir());
    }
    let clock: &Arc<ManualClock> = &core.clock;
    assert_eq!(clock.now(), START);
    assert_eq!(core.rt.block_on(async { 1 }), 1);
    let token: &String = &core.token;
    assert_eq!(core.bearer(), format!("Bearer {token}"));
    let client: &Client = &core;
    assert_eq!(client.port, core.port);

    core.set_password(PASSWORD);
    let rows: i64 = core
        .db()
        .query_row("SELECT count(*) FROM demo", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 0);
    assert_eq!(core.get("/api/auth/state").json()["passwordSet"], true);
    let r = core.req("GET", "/api/auth/state", &[], None);
    assert_eq!(r.status, 200, "{}", r.body);

    assert_eq!(core.state().home, Some(core.home()));
    let proxy = ProxyOrigin::parse("https://mypc.example").unwrap();
    core.no_home = true;
    core.proxy_origins = vec![proxy.clone()];
    core.restart();
    assert_eq!(core.state().home, None);
    assert_eq!(core.state().proxy_origins, [proxy]);
    let client: &Client = &core;
    assert_eq!(client.port, core.port);

    core.stop();
    assert_eq!(stops.load(Ordering::SeqCst), 2);
}

#[test]
#[should_panic(expected = "boom")]
fn part_core_panics_when_the_part_fails() {
    PartCore::<(), ()>::start(
        PathRules::new(Vec::new()),
        MIGRATIONS.to_vec(),
        (),
        |_, ()| Box::pin(async { Err("boom".to_string()) }),
    );
}

fn publish(c: &Client, times: usize) {
    let bearer = c.bearer();
    let headers = [("Authorization", bearer.as_str()), JSON];
    let r = c.req(
        "POST",
        "/api/demo/publish",
        &headers,
        Some(&times.to_string()),
    );
    assert_eq!(r.status, 200, "{}", r.body);
}

fn connect(c: &Client, query: &str) -> Socket {
    try_connect(c, query, &[("Authorization", &c.bearer())]).unwrap()
}

/// The `run` of a `hello` that says `seq`.
fn hello_run(hello: &Value, seq: u64) -> String {
    let run = hello["data"]["run"].as_str().unwrap();
    let expected = json!({
        "machine": "local", "seq": 0, "type": "hello", "session": null,
        "data": { "run": run, "seq": seq },
    });
    assert_eq!(hello, &expected);
    run.to_string()
}

fn event(seq: u64, n: u64) -> Value {
    json!({
        "machine": "local", "seq": seq, "type": "demo.x", "session": "s1", "data": { "n": n },
    })
}

#[test]
fn part_core_events_send_hello_then_the_bus() {
    let (core, _) = start();
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    let headers = [("Cookie", cookie.as_str()), ("Origin", &origin(&core))];
    let mut browser = try_connect(&core, "since=0", &headers).unwrap();
    let mut token = connect(&core, "since=0");
    for socket in [&mut browser, &mut token] {
        hello_run(&next(socket), 0);
    }
    publish(&core, 2);
    for socket in [&mut browser, &mut token] {
        assert_eq!(next(socket), event(1, 0));
        assert_eq!(next(socket), event(2, 1));
    }
}

#[test]
fn part_core_events_replay_from_since() {
    let (core, _) = start();
    core.set_password(PASSWORD);
    publish(&core, 3);
    let mut socket = connect(&core, "since=2");
    let run = hello_run(&next(&mut socket), 3);
    assert_eq!(next(&mut socket), event(3, 2));

    // The first is no longer kept.
    publish(&core, BUFFER - 2);
    let last = BUFFER as u64 + 1;
    let mut socket = connect(&core, &format!("since=0&run={run}"));
    hello_run(&next(&mut socket), last);
    let resync = next(&mut socket);
    assert_eq!(
        (&resync["type"], &resync["seq"]),
        (&json!("resync"), &json!(last))
    );
}

#[test]
fn part_core_events_need_sign_in() {
    let (core, _) = start();
    core.set_password(PASSWORD);
    let (status, body) = try_connect(&core, "since=0", &[]).err().unwrap();
    let e = ApiError::unauthorized();
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (status, &body["error"]["code"]),
        (e.status.as_u16(), &json!(e.code))
    );
}

#[test]
fn part_core_events_close_on_stop() {
    let (mut core, _) = start();
    core.set_password(PASSWORD);
    for end in [PartCore::restart, PartCore::stop] {
        let mut socket = connect(&core, "since=0");
        next(&mut socket);
        end(&mut core);
        match read_message(&mut socket).unwrap() {
            Message::Close(Some(frame)) => assert_eq!(u16::from(frame.code), 1001),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn part_core_can_leave_the_events_to_the_part() {
    let core = PartCore::<(), ()>::start_with_own_events(
        PathRules::new(Vec::new()),
        MIGRATIONS.to_vec(),
        (),
        |_, ()| {
            let part = Part {
                router: Router::new().route("/api/events", get(|| async { "the part's own" })),
                state: (),
                stop: Box::new(|| Box::pin(async {})),
            };
            Box::pin(async { Ok(part) })
        },
    );
    core.set_password(PASSWORD);
    let r = get_with_token(&core, "/api/events");
    assert_eq!((r.status, r.body.as_str()), (200, "the part's own"));
}
