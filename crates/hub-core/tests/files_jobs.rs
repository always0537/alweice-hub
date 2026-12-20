//! Copying and moving in the background (PRD-38 I12) over real HTTP, against a temporary home
//! folder.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const JOBS: &str = "/api/files/jobs";

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    c.req(
        "POST",
        path,
        &[("Cookie", cookie), JSON],
        Some(&body.to_string()),
    )
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn start(c: &TestCore, cookie: &str, op: &str, sources: &[&Path], dest: &Path) -> Resp {
    let sources: Vec<String> = sources.iter().map(|p| text(p)).collect();
    post(
        c,
        cookie,
        JOBS,
        &json!({"op": op, "sources": sources, "dest": text(dest)}),
    )
}

/// Starts a job that must be accepted; its id.
fn started(c: &TestCore, cookie: &str, op: &str, sources: &[&Path], dest: &Path) -> String {
    let r = start(c, cookie, op, sources, dest);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["job"]["id"].as_str().unwrap().to_string()
}

fn list(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = c.req("GET", JOBS, &[("Cookie", cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["jobs"].as_array().unwrap().clone()
}

fn job(c: &TestCore, cookie: &str, id: &str) -> Option<Value> {
    list(c, cookie).into_iter().find(|j| j["id"] == id)
}

/// Waits up to 20 seconds for the job to be in `state`.
fn wait_state(c: &TestCore, cookie: &str, id: &str, state: &str) -> Value {
    let mut last = Value::Null;
    common::machines::eventually(Duration::from_secs(20), state, || {
        last = job(c, cookie, id).unwrap_or(Value::Null);
        last["state"] == state
    });
    last
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

/// `home/src/a.txt` and `home/dest/`.
fn one_file(c: &TestCore) -> (std::path::PathBuf, std::path::PathBuf) {
    let (src, dest) = (c.home().join("src"), c.home().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dest).unwrap();
    fs::write(src.join("a.txt"), b"a").unwrap();
    (src.join("a.txt"), dest)
}

/// `home/src/x.txt` and `home/dest/x.txt`: a copy that asks.
fn clash(c: &TestCore) -> (std::path::PathBuf, std::path::PathBuf) {
    let (src, dest) = (c.home().join("src"), c.home().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dest).unwrap();
    fs::write(src.join("x.txt"), b"new").unwrap();
    fs::write(dest.join("x.txt"), b"old").unwrap();
    (src.join("x.txt"), dest)
}

#[test]
fn bad_starts_are_refused() {
    let (c, cookie) = core();
    let (file, dest) = one_file(&c);
    let r = post(
        &c,
        &cookie,
        JOBS,
        &json!({"op": "link", "sources": [text(&file)], "dest": text(&dest)}),
    );
    assert_error(&r, 400, "BAD_REQUEST");
    let too_many: Vec<String> = (0..=1000).map(|n| format!("~/f{n}")).collect();
    for sources in [json!([]), json!("~/a"), json!([1]), json!(too_many)] {
        let r = post(
            &c,
            &cookie,
            JOBS,
            &json!({"op": "copy", "sources": sources, "dest": text(&dest)}),
        );
        assert_error(&r, 400, "BAD_REQUEST");
    }
    let r = post(
        &c,
        &cookie,
        JOBS,
        &json!({"op": "copy", "sources": ["src/a.txt"], "dest": text(&dest)}),
    );
    assert_error(&r, 400, "DIR_NOT_ABSOLUTE");
    let r = start(&c, &cookie, "copy", &[&file], &c.home().join("nowhere"));
    assert_error(&r, 404, "DIR_NOT_FOUND");
    let r = start(&c, &cookie, "copy", &[&file], &file);
    assert_error(&r, 400, "NOT_A_DIR");
    let r = start(&c, &cookie, "copy", &[&file], &c.data_dir());
    assert_error(&r, 403, "PATH_LOCKED");

    let folder = c.home().join("a");
    fs::create_dir_all(folder.join("sub")).unwrap();
    let r = start(&c, &cookie, "move", &[&folder], &folder.join("sub"));
    assert_error(&r, 400, "INTO_ITSELF");
    assert_eq!(
        r.json()["error"]["message"],
        "Can't move a folder into itself."
    );
    let r = start(&c, &cookie, "copy", &[&folder], &folder);
    assert_error(&r, 400, "INTO_ITSELF");
    assert_eq!(
        r.json()["error"]["message"],
        "Can't copy a folder into itself."
    );
    assert!(list(&c, &cookie).is_empty());
}

#[test]
fn a_move_into_where_it_is_is_done_at_once() {
    let (c, cookie) = core();
    let (file, _) = one_file(&c);
    let r = start(&c, &cookie, "move", &[&file], &c.home().join("src"));
    assert_eq!(r.status, 200, "{}", r.body);
    let job = &r.json()["job"];
    assert_eq!(job["state"], "done", "{job}");
    assert_eq!(job["results"], json!([]));
    assert_eq!(fs::read(&file).unwrap(), b"a");
}

#[test]
fn a_protected_item_is_copied_but_not_moved() {
    let (c, cookie) = core();
    let (_, dest) = one_file(&c);
    let hubs = c.data_dir().join("note.txt");
    fs::write(&hubs, b"hub").unwrap();
    let id = started(&c, &cookie, "move", &[&hubs], &dest);
    let job = wait_state(&c, &cookie, &id, "done");
    assert_eq!(job["results"][0]["rel"], "note.txt", "{job}");
    assert_eq!(job["results"][0]["error"]["code"], "PATH_LOCKED", "{job}");
    assert!(hubs.is_file());
    assert!(!dest.join("note.txt").exists());

    let id = started(&c, &cookie, "copy", &[&hubs], &dest);
    let job = wait_state(&c, &cookie, &id, "done");
    assert_eq!(job["results"], json!([]), "{job}");
    assert_eq!(fs::read(dest.join("note.txt")).unwrap(), b"hub");
    assert!(hubs.is_file());
}

#[test]
fn answering_cancelling_and_dismissing() {
    let (c, cookie) = core();
    let (file, dest) = clash(&c);
    let r = start(&c, &cookie, "copy", &[&file], &dest);
    assert_eq!(r.status, 200, "{}", r.body);
    let first = r.json()["job"].clone();
    assert!(
        first["state"] == "checking" || first["state"] == "asking",
        "{first}"
    );
    let id = first["id"].as_str().unwrap().to_string();
    let asking = wait_state(&c, &cookie, &id, "asking");
    assert_eq!(
        asking["conflicts"],
        json!([{"rel": "x.txt", "existing": "file", "incoming": "file"}])
    );
    let answer = format!("{JOBS}/{id}/answer");
    let r = post(&c, &cookie, &answer, &json!({"answers": {"x.txt": "keep"}}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["job"]["id"], id.as_str());
    let done = wait_state(&c, &cookie, &id, "done");
    assert_eq!(done["results"], json!([]), "{done}");
    assert_eq!(fs::read(dest.join("x (1).txt")).unwrap(), b"new");
    let r = post(&c, &cookie, &answer, &json!({"answers": {"x.txt": "keep"}}));
    assert_error(&r, 409, "JOB_NOT_ASKING");

    let gone = "01JF0000000000000000000000";
    for action in ["answer", "cancel", "dismiss"] {
        let r = post(
            &c,
            &cookie,
            &format!("{JOBS}/{gone}/{action}"),
            &json!({"answers": {}}),
        );
        assert_error(&r, 404, "JOB_NOT_FOUND");
    }
    let r = post(&c, &cookie, &format!("{JOBS}/{id}/cancel"), &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(job(&c, &cookie, &id).unwrap()["state"], "done");
    let r = post(&c, &cookie, &format!("{JOBS}/{id}/dismiss"), &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert!(job(&c, &cookie, &id).is_none());
}

#[test]
fn cancelling_while_asking_stops_at_once_and_dismiss_waits_for_the_end() {
    let (c, cookie) = core();
    let (file, dest) = clash(&c);
    let id = started(&c, &cookie, "copy", &[&file], &dest);
    wait_state(&c, &cookie, &id, "asking");
    let r = post(&c, &cookie, &format!("{JOBS}/{id}/dismiss"), &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(job(&c, &cookie, &id).unwrap()["state"], "asking");
    let r = post(&c, &cookie, &format!("{JOBS}/{id}/cancel"), &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["job"]["state"], "cancelled");
    assert_eq!(fs::read(dest.join("x.txt")).unwrap(), b"old");
    assert!(!dest.join("x (1).txt").exists());
}

#[test]
fn a_job_goes_on_without_its_connection_and_is_gone_after_a_restart() {
    let (mut c, cookie) = core();
    let (file, dest) = clash(&c);
    // Every request is a connection of its own, closed once answered.
    let id = started(&c, &cookie, "copy", &[&file], &dest);
    wait_state(&c, &cookie, &id, "asking");
    let other = sign_in(&c);
    let r = post(
        &c,
        &other,
        &format!("{JOBS}/{id}/answer"),
        &json!({"answers": {"x.txt": "replace"}}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    wait_state(&c, &other, &id, "done");
    assert_eq!(fs::read(dest.join("x.txt")).unwrap(), b"new");

    let id = started(&c, &cookie, "copy", &[&file], &dest);
    wait_state(&c, &cookie, &id, "asking");
    c.restart();
    let cookie = sign_in(&c);
    assert!(list(&c, &cookie).is_empty());
    let r = post(
        &c,
        &cookie,
        &format!("{JOBS}/{id}/answer"),
        &json!({"answers": {"x.txt": "keep"}}),
    );
    assert_error(&r, 404, "JOB_NOT_FOUND");
}

#[test]
fn the_item_delay_slows_a_job_down_for_tests() {
    let (mut c, _) = core();
    c.job_item_delay = Some(Duration::from_millis(200));
    c.restart();
    let cookie = sign_in(&c);
    let src = c.home().join("src");
    let dest = c.home().join("dest");
    fs::create_dir_all(&dest).unwrap();
    let files: Vec<std::path::PathBuf> = (1..=3)
        .map(|n| {
            let p = src.join(format!("f{n}"));
            fs::create_dir_all(&src).unwrap();
            fs::write(&p, b"f").unwrap();
            p
        })
        .collect();
    let sources: Vec<&Path> = files.iter().map(|p| p.as_path()).collect();
    let began = Instant::now();
    let id = started(&c, &cookie, "copy", &sources, &dest);
    let mut seen: Vec<u64> = Vec::new();
    loop {
        let job = job(&c, &cookie, &id).unwrap();
        if job["state"] == "done" {
            break;
        }
        if job["state"] == "running" {
            seen.push(job["done"].as_u64().unwrap());
        }
        assert!(began.elapsed() < Duration::from_secs(20), "{job}");
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(began.elapsed() >= Duration::from_millis(600));
    assert_eq!(seen.first(), Some(&0), "{seen:?}");
    assert!(seen.iter().any(|&d| d > 0), "{seen:?}");
}

#[test]
fn without_the_item_delay_a_job_does_not_wait() {
    let (c, cookie) = core();
    let src = c.home().join("src");
    fs::create_dir_all(&src).unwrap();
    let dest = c.home().join("dest");
    fs::create_dir_all(&dest).unwrap();
    let files: Vec<std::path::PathBuf> = (1..=3)
        .map(|n| {
            let p = src.join(format!("f{n}"));
            fs::write(&p, b"f").unwrap();
            p
        })
        .collect();
    let sources: Vec<&Path> = files.iter().map(|p| p.as_path()).collect();
    let began = Instant::now();
    let id = started(&c, &cookie, "copy", &sources, &dest);
    while job(&c, &cookie, &id).unwrap()["state"] != "done" {
        assert!(began.elapsed() < Duration::from_millis(600));
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The event socket, from now on.
fn events(c: &TestCore) -> Socket {
    let since = c.sessions().seq();
    try_connect(
        c,
        &format!("since={since}"),
        &[("Authorization", &c.bearer())],
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// The `files.job` events of job `id` until it is done, within 20 seconds.
fn job_events(socket: &mut Socket, id: &str) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut out = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "no end: {out:?}");
        let message = next(socket);
        if message["type"] != "files.job" || message["data"]["job"]["id"] != id {
            continue;
        }
        assert_eq!(message["session"], Value::Null, "{message}");
        let state = message["data"]["job"]["state"].clone();
        out.push(message);
        if state == "done" {
            return out;
        }
    }
}

#[test]
fn a_job_is_told_on_the_event_socket() {
    let (c, cookie) = core();
    let (file, dest) = clash(&c);
    let mut socket = events(&c);
    let id = started(&c, &cookie, "copy", &[&file], &dest);
    wait_state(&c, &cookie, &id, "asking");
    let r = post(
        &c,
        &cookie,
        &format!("{JOBS}/{id}/answer"),
        &json!({"answers": {"x.txt": "skip"}}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let events = job_events(&mut socket, &id);
    let mut states: Vec<&str> = Vec::new();
    for event in &events {
        let state = event["data"]["job"]["state"].as_str().unwrap();
        if states.last() != Some(&state) {
            states.push(state);
        }
    }
    assert_eq!(states, ["checking", "asking", "running", "done"]);
    let last = &events.last().unwrap()["data"]["job"];
    for field in [
        "id",
        "op",
        "dest",
        "state",
        "conflicts",
        "done",
        "total",
        "bytes",
        "totalBytes",
        "current",
        "results",
        "at",
    ] {
        assert!(last.get(field).is_some(), "{field}: {last}");
    }
}

/// The five routes, by method and path, for job `id`.
fn routes(id: &str) -> Vec<(&'static str, String, Option<String>)> {
    let body = Some(json!({"answers": {}}).to_string());
    vec![
        ("GET", JOBS.to_string(), None),
        (
            "POST",
            JOBS.to_string(),
            Some(json!({"op": "copy", "sources": ["~/src/a.txt"], "dest": "~/dest"}).to_string()),
        ),
        ("POST", format!("{JOBS}/{id}/answer"), body.clone()),
        ("POST", format!("{JOBS}/{id}/cancel"), body.clone()),
        ("POST", format!("{JOBS}/{id}/dismiss"), body),
    ]
}

#[test]
fn the_jobs_take_a_browser() {
    let (c, cookie) = core();
    one_file(&c);
    let bearer = c.bearer();
    for (method, path, body) in routes("01JF0000000000000000000000") {
        let r = c.req(
            method,
            &path,
            &[("Authorization", &bearer), JSON],
            body.as_deref(),
        );
        assert_error(&r, 403, "BROWSER_ONLY");
        let r = c.req(method, &path, &[JSON], body.as_deref());
        assert_eq!(r.status, 401, "{path}: {}", r.body);
    }
    assert!(!c.home().join("dest").join("a.txt").exists());
    assert!(list(&c, &cookie).is_empty());

    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body) in routes("01JF0000000000000000000000") {
        let r = c.req(method, &path, &[("Cookie", &cookie), JSON], body.as_deref());
        assert_error(&r, 423, "LOCKED");
    }
    assert!(!c.home().join("dest").join("a.txt").exists());
}

#[test]
fn this_cores_token_never_reaches_a_remotes_jobs() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (method, path, body) in routes("01JF0000000000000000000000") {
        for auth in [
            vec![("Authorization", bearer.as_str()), JSON],
            vec![("Authorization", bearer.as_str()), VIA, JSON],
        ] {
            let r = a.req(
                method,
                &format!("/api/machines/m1{path}"),
                &auth,
                body.as_deref(),
            );
            assert_error(&r, 403, "BROWSER_ONLY");
        }
        assert!(remote.seen_at(&path).is_empty(), "{path}");
    }
}

#[test]
fn a_browser_pastes_on_another_core() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let (file, dest) = one_file(&b);
    connect_to(&a, "m1", &b);
    let r = post(
        &a,
        &cookie,
        &format!("/api/machines/m1{JOBS}"),
        &json!({"op": "copy", "sources": [text(&file)], "dest": text(&dest)}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["job"]["id"].as_str().unwrap().to_string();
    common::machines::eventually(Duration::from_secs(20), "done on b", || {
        let r = a.req(
            "GET",
            &format!("/api/machines/m1{JOBS}"),
            &[("Cookie", &cookie)],
            None,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|j| j["id"] == id.as_str() && j["state"] == "done")
    });
    assert_eq!(fs::read(b.home().join("dest").join("a.txt")).unwrap(), b"a");
}
