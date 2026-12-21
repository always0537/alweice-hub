//! `/api/transfers` (PRD-39 I11, I12): planning, starting, listing, cancelling and clearing the
//! transfers of this machine's queue, and their events. A is this machine, signed in with a
//! cookie; B is another core in this process, A's machine `m1`.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::live::PASSWORD;
use common::machines::{browser, connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, Socket, TestCore, next, read_message, sign_in, try_connect};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite;

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

const ID: &str = "01JF0000000000000000000000";

/// A core with the password set, so a browser can sign in.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

/// Every route, with a body a browser could send.
fn routes(plan: &Value) -> Vec<(&'static str, String, Option<String>)> {
    vec![
        ("GET", "/api/transfers".into(), None),
        (
            "POST",
            "/api/transfers".into(),
            Some(json!({"plan": ID}).to_string()),
        ),
        ("POST", "/api/transfers/plan".into(), Some(plan.to_string())),
        ("POST", "/api/transfers/clear".into(), Some("{}".into())),
        (
            "POST",
            format!("/api/transfers/{ID}/cancel"),
            Some("{}".into()),
        ),
        ("GET", format!("/api/transfers/{ID}/results"), None),
    ]
}

fn with(
    c: &TestCore,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    let mut all = headers.to_vec();
    if method != "GET" {
        all.push(JSON);
    }
    c.req(method, path, &all, body)
}

// ---- V15 ----

#[test]
fn only_a_signed_in_browser_may_use_the_transfers() {
    let a = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let src = a.home().join("data");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let plan = json!({"op": "move", "from": "local", "paths": [s(&src)], "to": "m1",
                      "dest": s(&dest)});
    let bearer = a.bearer();
    for (method, path, body) in routes(&plan) {
        let token = [("Authorization", bearer.as_str())];
        let r = with(&a, method, &path, &token, body.as_deref());
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{path}"
        );
        // What another hub's forwarding adds for a browser is taken from a token's holder too.
        let forwarded = [
            ("Authorization", bearer.as_str()),
            ("x-alweice-via", "browser"),
        ];
        let r = with(&a, method, &path, &forwarded, body.as_deref());
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{path}"
        );
        let r = with(&a, method, &path, &[], body.as_deref());
        assert_eq!(r.status, 401, "{path}: {}", r.body);
    }
    let cookie = sign_in(&a);
    let r = browser(&a, &cookie, "GET", "/api/transfers", None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["transfers"], json!([]));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(src.join("a.txt").is_file());
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}

#[test]
fn a_locked_browser_gets_423() {
    let a = core();
    let cookie = sign_in(&a);
    let r = browser(&a, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let plan = json!({"op": "copy", "from": "local", "paths": ["/x"], "to": "m1", "dest": "/y"});
    for (method, path, body) in routes(&plan) {
        let r = browser(&a, &cookie, method, &path, body.as_deref());
        assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"), "{path}");
    }
}

#[test]
fn the_transfers_are_never_forwarded() {
    let a = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let cookie = sign_in(&a);
    for (method, path) in [
        ("GET", "/api/machines/m1/api/transfers"),
        ("POST", "/api/machines/m1/api/transfers"),
        ("POST", "/api/machines/m1/api/transfers/plan"),
        ("POST", "/api/machines/m1/api/transfers/clear"),
        ("GET", "/api/machines/m1/api/transfers/x/results"),
    ] {
        let r = browser(
            &a,
            &cookie,
            method,
            path,
            (method == "POST").then_some("{}"),
        );
        assert_eq!(
            (r.status, r.code().as_str()),
            (404, "NOT_FORWARDED"),
            "{path}"
        );
    }
    // The relay opens the remote's event socket itself; nothing reaches the transfers.
    let seen = remote.seen();
    assert!(
        seen.iter().all(|r| !r.path.starts_with("/api/transfers")),
        "{:?}",
        seen.iter().map(|r| &r.path).collect::<Vec<_>>()
    );
}

/// A signed in, B its machine `m1`.
struct Two {
    a: TestCore,
    b: TestCore,
    cookie: String,
}

fn two() -> Two {
    let a = core();
    let b = core();
    connect_to(&a, "m1", &b);
    let cookie = sign_in(&a);
    Two { a, b, cookie }
}

impl Two {
    fn post(&self, path: &str, body: &Value) -> Resp {
        browser(&self.a, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    fn get(&self, path: &str) -> Resp {
        browser(&self.a, &self.cookie, "GET", path, None)
    }

    /// `<A home>/data` with `a.txt` and `sub/b.bin`; `<B home>/in`, empty.
    fn data(&self) -> (String, String) {
        let src = self.a.home().join("data");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), "aaa").unwrap();
        fs::write(src.join("sub").join("b.bin"), "bbbbb").unwrap();
        let dest = self.b.home().join("in");
        fs::create_dir_all(&dest).unwrap();
        (s(&src), s(&dest))
    }

    fn plan(&self, op: &str, paths: &[&str], dest: &str) -> Resp {
        self.post(
            "/api/transfers/plan",
            &json!({"op": op, "from": "local", "paths": paths, "to": "m1", "dest": dest}),
        )
    }
}

fn assert_code(r: &Resp, status: u16, code: &str) {
    assert_eq!((r.status, r.code().as_str()), (status, code), "{}", r.body);
}

// ---- V1 ----

#[test]
fn a_plan_answers_what_would_go() {
    let t = two();
    let (src, dest) = t.data();
    let r = t.plan("copy", &[&src], &dest);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("cache-control"), Some("no-store"));
    let got = r.json();
    let id = got["plan"].as_str().unwrap();
    assert_eq!(id.len(), 26, "{id}");
    assert_eq!(
        got,
        json!({"plan": id, "files": 2, "bytes": 8, "conflicts": [], "renamed": []})
    );
    // Planning makes nothing at B.
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}

// ---- V2 ----

#[test]
fn a_name_taken_at_y_is_a_conflict() {
    let t = two();
    let (src, dest) = t.data();
    fs::create_dir_all(Path::new(&dest).join("data")).unwrap();
    fs::write(Path::new(&dest).join("data").join("a.txt"), "old").unwrap();
    let r = t.plan("copy", &[&src], &dest);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["conflicts"],
        json!([{"rel": "data/a.txt", "existing": "file", "incoming": "file"}])
    );
}

// ---- V5 ----

#[test]
fn a_plan_comes_in_batches() {
    let mut t = two();
    let (src, dest) = t.data();
    let other = t.a.home().join("c.txt");
    fs::write(&other, "cc").unwrap();
    let r = t.post(
        "/api/transfers/plan",
        &json!({"op": "copy", "from": "local", "paths": [src], "to": "m1", "dest": dest,
                "final": false}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["plan"].as_str().unwrap().to_string();
    assert_eq!(r.json(), json!({"plan": id}));
    let r = t.post(
        "/api/transfers/plan",
        &json!({"plan": id, "paths": [s(&other)], "final": true}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["files"], 3);
    assert_eq!(r.json()["bytes"], 10);
    let r = t.post(
        "/api/transfers/plan",
        &json!({"plan": "01JF9999999999999999999999", "paths": [s(&other)]}),
    );
    assert_code(&r, 404, "PLAN_GONE");
    // Gone once kept for ten minutes.
    let r = t.post(
        "/api/transfers/plan",
        &json!({"op": "copy", "from": "local", "paths": [s(&other)], "to": "m1",
                "dest": dest, "final": false}),
    );
    let late = r.json()["plan"].as_str().unwrap().to_string();
    t.a.clock.advance(600);
    // The sign-in locks after that long too.
    t.cookie = sign_in(&t.a);
    let r = t.post("/api/transfers/plan", &json!({"plan": late, "paths": []}));
    assert_code(&r, 404, "PLAN_GONE");
    // At most 1000 paths in all.
    let many: Vec<String> = (0..600).map(|n| format!("{src}/{n}")).collect();
    let r = t.post(
        "/api/transfers/plan",
        &json!({"op": "copy", "from": "local", "paths": many, "to": "m1", "dest": dest,
                "final": false}),
    );
    let id = r.json()["plan"].as_str().unwrap().to_string();
    let more: Vec<String> = (600..1001).map(|n| format!("{src}/{n}")).collect();
    let r = t.post("/api/transfers/plan", &json!({"plan": id, "paths": more}));
    assert_code(&r, 400, "BAD_REQUEST");
}

// ---- V6 ----

#[test]
fn a_machine_that_cannot_be_used_is_refused() {
    let t = two();
    let (src, dest) = t.data();
    connect_route(&t.a, "m2", hub_core::machines::Route::Offline);
    connect_route(&t.a, "m3", hub_core::machines::Route::Incompatible);
    let to =
        |m: &str| json!({"op": "copy", "from": "local", "paths": [src], "to": m, "dest": dest});
    let r = t.post("/api/transfers/plan", &to("m2"));
    assert_code(&r, 409, "MACHINE_UNAVAILABLE");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("m2")
    );
    let r = t.post("/api/transfers/plan", &to("m3"));
    assert_code(&r, 409, "MACHINE_INCOMPATIBLE");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("m3")
    );
    let r = t.post("/api/transfers/plan", &to("local"));
    assert_code(&r, 400, "BAD_REQUEST");
    let r = t.post("/api/transfers/plan", &to("nope"));
    assert_code(&r, 404, "MACHINE_NOT_FOUND");
    let mut bad_op = to("m1");
    bad_op["op"] = json!("link");
    let r = t.post("/api/transfers/plan", &bad_op);
    assert_code(&r, 400, "BAD_REQUEST");
}

impl Two {
    /// Plans `paths` to `dest` at B and starts it with `answers`: the transfer.
    fn start(&self, paths: &[&str], dest: &str, answers: Value) -> Value {
        let r = self.plan("copy", paths, dest);
        assert_eq!(r.status, 200, "{}", r.body);
        let plan = r.json()["plan"].clone();
        let r = self.post("/api/transfers", &json!({"plan": plan, "answers": answers}));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["transfer"].clone()
    }

    fn listed(&self) -> Vec<Value> {
        let r = self.get("/api/transfers");
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["transfers"].as_array().unwrap().clone()
    }

    /// Transfer `id` once it ended, within `secs`.
    fn ended(&self, id: &str, secs: u64) -> Value {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            let found = self.listed().into_iter().find(|t| t["id"] == id).unwrap();
            if !found["ended"].is_null() {
                return found;
            }
            assert!(Instant::now() < until, "{found}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Each item of transfer `id`: its `dest_rel` and answer.
    fn items(&self, id: &str) -> Vec<(String, String)> {
        let db = self.a.db();
        let mut stmt = db
            .prepare("SELECT dest_rel, answer FROM transfer_items WHERE transfer = ?1 ORDER BY seq")
            .unwrap();
        stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

fn read_tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<(String, Vec<u8>)> = common::files_under(dir)
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            let rel = p
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (rel, fs::read(&p).unwrap())
        })
        .collect();
    found.sort();
    found
}

// ---- V7 ----

#[test]
fn a_planned_transfer_starts_and_ends() {
    let t = two();
    let (src, dest) = t.data();
    let r = t.plan("copy", &[&src], &dest);
    let plan = r.json()["plan"].clone();
    let r = t.post("/api/transfers", &json!({"plan": plan}));
    assert_eq!(r.status, 200, "{}", r.body);
    let transfer = r.json()["transfer"].clone();
    let mut keys: Vec<&str> = transfer
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "at",
            "bytes",
            "count",
            "dest",
            "doneBytes",
            "doneFiles",
            "ended",
            "eta",
            "failed",
            "files",
            "from",
            "id",
            "name",
            "op",
            "speed",
            "state",
            "to",
            "wait"
        ]
    );
    assert_eq!(transfer["id"], plan);
    assert!(
        ["queued", "running"].contains(&transfer["state"].as_str().unwrap()),
        "{transfer}"
    );
    assert_eq!(
        (
            &transfer["op"],
            &transfer["from"],
            &transfer["to"],
            &transfer["name"]
        ),
        (
            &json!("copy"),
            &json!("local"),
            &json!("m1"),
            &json!("data")
        )
    );
    assert_eq!(
        (transfer["files"].as_i64(), transfer["bytes"].as_i64()),
        (Some(2), Some(8))
    );
    let done = t.ended(plan.as_str().unwrap(), 60);
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["doneFiles"], 2);
    assert_eq!(
        read_tree(&Path::new(&dest).join("data")),
        read_tree(Path::new(&src))
    );
    let r = t.post("/api/transfers", &json!({"plan": plan}));
    assert_code(&r, 404, "PLAN_GONE");
}

// ---- V8 ----

#[test]
fn the_answers_to_the_conflicts_are_followed() {
    let t = two();
    let (src, dest) = t.data();
    let at_b = Path::new(&dest).join("data");
    fs::create_dir_all(&at_b).unwrap();
    fs::write(at_b.join("a.txt"), "old").unwrap();
    // A file where a folder comes.
    fs::write(at_b.join("sub"), "a file").unwrap();
    let kept = t.start(
        &[&src],
        &dest,
        json!({"data/a.txt": "keep", "data/sub": "skip"}),
    );
    let id = kept["id"].as_str().unwrap();
    assert_eq!(
        t.items(id),
        [
            ("data".into(), "fail".into()),
            ("data/a.txt".into(), "keep".into())
        ]
    );
    assert_eq!(t.ended(id, 60)["state"], "done");
    let r = t.get(&format!("/api/transfers/{id}/results"));
    assert_eq!(r.status, 200, "{}", r.body);
    let items = r.json()["items"].clone();
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["rel"], "data/a.txt");
    let saved = items[0]["savedAs"].as_str().unwrap();
    assert_ne!(saved, "data/a.txt");
    assert_eq!(fs::read(Path::new(&dest).join(saved)).unwrap(), b"aaa");
    assert_eq!(fs::read(at_b.join("a.txt")).unwrap(), b"old");
    // Not answered: skipped.
    let skipped = t.start(&[&src], &dest, json!({}));
    let id = skipped["id"].as_str().unwrap();
    let rels: Vec<String> = t.items(id).into_iter().map(|i| i.0).collect();
    assert_eq!(rels, ["data"]);
}

// ---- V10 ----

#[test]
fn a_transfer_is_cancelled_once() {
    let mut t = two();
    t.a.transfer_item_delay = Some(Duration::from_secs(1));
    t.a.restart();
    connect_to(&t.a, "m1", &t.b);
    t.cookie = sign_in(&t.a);
    let (src, dest) = t.data();
    let started = t.start(&[&src], &dest, json!({}));
    let path = format!("/api/transfers/{}/cancel", started["id"].as_str().unwrap());
    let r = t.post(&path, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    let first = r.json()["transfer"].clone();
    assert_eq!(first["state"], "cancelled", "{first}");
    assert!(first["ended"].is_i64());
    let r = t.post(&path, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["transfer"], first);
    let r = t.post(&format!("/api/transfers/{ID}/cancel"), &json!({}));
    assert_code(&r, 404, "TRANSFER_NOT_FOUND");
    assert_eq!(
        r.json()["error"]["message"],
        "This transfer is no longer listed."
    );
}

// ---- V11: Details ----

#[test]
fn the_results_list_the_items_that_failed_or_were_renamed() {
    let t = two();
    let (src, dest) = t.data();
    let gone = s(&t.a.home().join("gone"));
    let started = t.start(&[&gone, &src], &dest, json!({}));
    let id = started["id"].as_str().unwrap();
    assert_eq!(started["count"], 2);
    assert_eq!(started["name"], "gone");
    let ended = t.ended(id, 60);
    assert_eq!(ended["state"], "partial", "{ended}");
    // Two cores on one OS give no new names: one is written as the engine writes it.
    t.a.db()
        .execute(
            "INSERT INTO transfer_items (transfer, seq, top, rel, kind, dest_rel, answer, state)
             VALUES (?1, 99, ?2, 'a:b.png', 'file', 'data/a_b.png', 'fail', 'done')",
            rusqlite::params![id, src],
        )
        .unwrap();
    let r = t.get(&format!("/api/transfers/{id}/results"));
    assert_eq!(r.status, 200, "{}", r.body);
    let items = r.json()["items"].clone();
    assert_eq!(items[0]["rel"], "gone");
    assert_eq!(items[0]["error"]["code"], "ITEM_GONE");
    assert_eq!(
        items[1],
        json!({"rel": "data/a:b.png", "savedAs": "data/a_b.png"})
    );
    assert_eq!(items.as_array().unwrap().len(), 2, "{items}");
    let r = t.get(&format!("/api/transfers/{ID}/results"));
    assert_code(&r, 404, "TRANSFER_NOT_FOUND");
}

/// `c`'s event socket for the browser signed in with `cookie`, past its `hello`.
fn events(c: &TestCore, cookie: &str) -> Socket {
    let origin = common::origin(c);
    let mut socket = try_connect(c, "since=0", &[("Cookie", cookie), ("Origin", &origin)])
        .unwrap_or_else(|(status, body)| panic!("{status}: {body}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The `transfers.changed` events on `socket` until `done` holds for one, each with when it
/// came.
fn transfer_events(
    socket: &mut Socket,
    within: Duration,
    mut done: impl FnMut(&Value) -> bool,
) -> Vec<(Instant, Value)> {
    let until = Instant::now() + within;
    let mut seen = Vec::new();
    loop {
        assert!(Instant::now() < until, "{seen:?}");
        let event = next(socket);
        if event["type"] != "transfers.changed" {
            continue;
        }
        let end = done(&event);
        seen.push((Instant::now(), event));
        if end {
            return seen;
        }
    }
}

/// Every message on `socket` for `secs` seconds.
fn quiet_for(socket: &mut Socket, secs: u64) -> Vec<Value> {
    let until = Instant::now() + Duration::from_secs(secs);
    let mut seen = Vec::new();
    while Instant::now() < until {
        socket
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        match read_message(socket) {
            Ok(tungstenite::Message::Text(text)) => seen.push(serde_json::from_str(&text).unwrap()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => panic!("{e}"),
        }
    }
    seen
}

/// `two()` with each file taking a second.
fn slow_two() -> Two {
    let mut t = two();
    t.a.transfer_item_delay = Some(Duration::from_secs(1));
    t.a.restart();
    connect_to(&t.a, "m1", &t.b);
    t.cookie = sign_in(&t.a);
    t
}

/// `<A home>/<name>` holding `n` small files.
fn files(t: &Two, name: &str, n: usize) -> String {
    let dir = t.a.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    for i in 0..n {
        fs::write(dir.join(format!("f{i}")), format!("file {i}")).unwrap();
    }
    s(&dir)
}

// ---- V12 ----

#[test]
fn each_change_of_a_transfer_is_an_event_here_only() {
    let t = slow_two();
    let (_, dest) = t.data();
    let src = files(&t, "many", 6);
    let mut here = events(&t.a, &t.cookie);
    let b_cookie = sign_in(&t.b);
    let mut there = events(&t.b, &b_cookie);
    let started = t.start(&[&src], &dest, json!({}));
    let id = started["id"].clone();
    let seen = transfer_events(&mut here, Duration::from_secs(60), |e| {
        e["data"]["transfer"]["state"] == "done"
    });
    let first = &seen[0].1;
    assert_eq!(first["session"], Value::Null);
    assert_eq!(first["data"]["transfer"]["id"], id);
    assert_eq!(first["data"]["transfer"]["state"], "queued");
    assert!(seen.iter().all(|(_, e)| e["data"]["transfer"]["id"] == id));
    // The shape is the list's.
    assert_eq!(
        seen.last().unwrap().1["data"]["transfer"],
        t.listed().into_iter().find(|x| x["id"] == id).unwrap()
    );
    let running: Vec<Instant> = seen
        .iter()
        .filter(|(_, e)| e["data"]["transfer"]["state"] == "running")
        .map(|(at, _)| *at)
        .collect();
    assert!(running.len() >= 2, "{seen:?}");
    for (i, at) in running.iter().enumerate() {
        let within = running[i..]
            .iter()
            .take_while(|later| later.duration_since(*at) < Duration::from_secs(3))
            .count();
        assert!(within <= 4, "{within} events within 3 seconds");
    }
    // Nothing coming has no event to wait for, and B's bus runs on real time in its own core:
    // B's socket is read for a second after the whole transfer ended on A, long past when B
    // would have told any of it (each event goes out as soon as it happens).
    let at_b = quiet_for(&mut there, 1);
    assert!(
        at_b.iter().all(|e| e["type"] != "transfers.changed"),
        "{at_b:?}"
    );
}

// ---- V11: the list and clearing ----

#[test]
fn clearing_drops_the_transfers_that_ended() {
    let t = slow_two();
    let (src, dest) = t.data();
    let first = t.start(&[&src], &dest, json!({}));
    let first = first["id"].as_str().unwrap().to_string();
    assert_eq!(t.ended(&first, 60)["state"], "done");
    let more = files(&t, "more", 30);
    let second = t.start(&[&more], &dest, json!({}));
    let second = second["id"].as_str().unwrap().to_string();
    let ids: Vec<Value> = t.listed().into_iter().map(|x| x["id"].clone()).collect();
    assert_eq!(ids, [json!(second), json!(first)], "the newest first");
    let mut here = events(&t.a, &t.cookie);
    let r = t.post("/api/transfers/clear", &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"cleared": [first]}));
    let ids: Vec<Value> = t.listed().into_iter().map(|x| x["id"].clone()).collect();
    assert_eq!(ids, [json!(second)]);
    let seen = transfer_events(&mut here, Duration::from_secs(30), |e| {
        e["data"].get("cleared").is_some()
    });
    assert_eq!(seen.last().unwrap().1["data"], json!({"cleared": [first]}));
}

// ---- V13 ----

#[test]
fn after_a_restart_the_transfers_go_on() {
    let mut t = slow_two();
    let (_, dest) = t.data();
    let one = files(&t, "one", 4);
    let two = files(&t, "two", 3);
    let first = t.start(&[&one], &dest, json!({}))["id"].clone();
    let second = t.start(&[&two], &dest, json!({}))["id"].clone();
    t.a.restart();
    t.cookie = sign_in(&t.a);
    // m1 is still listed, not connected: the transfers wait for it.
    let m1 = t.a.machines().get(&"m1".to_string()).expect("m1 is listed");
    assert_ne!(m1.state, hub_core::machines::MachineState::Connected);
    common::machines::eventually(Duration::from_secs(30), "a transfer waits", || {
        t.listed().iter().any(|x| x["state"] == "waiting")
    });
    connect_to(&t.a, "m1", &t.b);
    for id in [&first, &second] {
        let ended = t.ended(id.as_str().unwrap(), 90);
        assert_eq!(ended["state"], "done", "{ended}");
    }
    assert_eq!(t.listed().len(), 2);
    for (name, n) in [("one", 4), ("two", 3)] {
        let got = Path::new(&dest).join(name);
        assert_eq!(fs::read_dir(&got).unwrap().count(), n, "{name}");
        assert_eq!(read_tree(&got), read_tree(&t.a.home().join(name)));
    }
}
