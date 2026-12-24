//! `/api/plugins*` (PRD-53). Marketplaces are Git repositories on this machine
//! (`common::plugins`); no real CLI and no real account is ever touched. Another machine is a
//! fake (`common::remote`).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::live::{PASSWORD, wait_until};
use common::machines::{browser, connect_route, route_to, with_token};
use common::plugins::{Repo, file_url, install, store, waiting_git};
use common::remote::ok_remote;
use common::{JSON, Resp, Socket, TestCore, files_under, next, sign_in, try_connect};
use hub_core::machines::{Reason, Route};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};

const JOBS: &str = "/api/plugins/jobs";
const MARKETPLACES: &str = "/api/plugins/marketplaces";
const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    core_with(|_| {})
}

fn core_with(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    let mut c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    configure(&mut c);
    c.restart();
    let cookie = sign_in(&c);
    (c, cookie)
}

/// A core whose git waits until [`open`] is called.
fn core_with_waiting_git(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    core_with(|c| {
        c.git = Some(waiting_git(c, &gate(c)));
        configure(c);
    })
}

fn gate(c: &TestCore) -> PathBuf {
    c.dir.path().join("gate")
}

fn open(c: &TestCore) {
    fs::write(gate(c), "").unwrap();
}

/// A marketplace called `name` that offers nothing.
fn empty(name: &str) -> Value {
    json!({ "name": name, "plugins": [] })
}

fn jobs(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", JOBS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["jobs"].as_array().unwrap().clone()
}

fn job(c: &TestCore, cookie: &str, id: &str) -> Option<Value> {
    jobs(c, cookie).into_iter().find(|job| job["id"] == id)
}

fn post_marketplace(c: &TestCore, cookie: &str, url: &str) -> Resp {
    let body = json!({ "url": url }).to_string();
    browser(c, cookie, "POST", MARKETPLACES, Some(&body))
}

/// The id of the job a request started.
fn started(r: &Resp) -> String {
    assert_eq!(r.status, 202, "{}", r.body);
    let body = r.json();
    let id = body["job"].as_str().unwrap();
    assert_eq!(body, json!({ "job": id }));
    id.to_string()
}

/// Waits until the job ended; how it failed, or `None` when it worked.
fn ended(c: &TestCore, cookie: &str, id: &str) -> Option<Value> {
    let mut found = None;
    wait_until("the job to end", || {
        found = job(c, cookie, id);
        found.as_ref().is_none_or(|job| job["state"] == "failed")
    });
    found
}

/// Adds the marketplace at `url`; its id.
fn add(c: &TestCore, cookie: &str, url: &str) -> String {
    let id = started(&post_marketplace(c, cookie, url));
    assert_eq!(ended(c, cookie, &id), None);
    let marketplaces = marketplaces(c);
    marketplaces.last().unwrap()["id"].as_str().unwrap().into()
}

/// The rows of the marketplaces, in the order they were added.
fn marketplaces(c: &TestCore) -> Vec<Value> {
    let db = c.db();
    let mut rows = db
        .prepare(
            "SELECT id, name, url, commit_id, refreshed_at FROM plugin_marketplaces ORDER BY rowid",
        )
        .unwrap();
    let read = |r: &rusqlite::Row| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "name": r.get::<_, String>(1)?,
            "url": r.get::<_, String>(2)?,
            "commit": r.get::<_, String>(3)?,
            "refreshed": r.get::<_, i64>(4)?,
        }))
    };
    rows.query_map([], read)
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn plugins_dir(c: &TestCore, name: &str) -> PathBuf {
    c.data_dir().join("plugins").join(name)
}

fn names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let name = |e: std::io::Result<fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
    let mut names: Vec<String> = entries.map(name).collect();
    names.sort();
    names
}

/// The core's events from the start of its run; the `hello` read.
fn events(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Every event sent so far and not read yet.
fn sent(c: &TestCore, socket: &mut Socket) -> Vec<Value> {
    c.sessions().publish("test.marker", None, json!({}));
    let mut events = Vec::new();
    loop {
        let event = next(socket);
        if event["type"] == "test.marker" {
            return events;
        }
        events.push(event);
    }
}

/// `needle` is in no file under the data folder, nor in `events`.
fn assert_nowhere(c: &TestCore, events: &[Value], needle: &str) {
    for file in files_under(&c.data_dir()) {
        let bytes = fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle} in {}",
            file.display()
        );
    }
    let events = serde_json::to_string(events).unwrap();
    assert!(!events.contains(needle), "{needle} in an event");
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

/// Every endpoint: method, path, body, and what a browser gets.
fn requests() -> Vec<(&'static str, &'static str, Option<&'static str>, u16)> {
    vec![
        ("GET", JOBS, None, 200),
        // Allowed, and then refused: the test starts no download.
        ("POST", MARKETPLACES, Some(r#"{"url":"-x"}"#), 400),
        (
            "POST",
            "/api/plugins/marketplaces/x/refresh",
            Some("{}"),
            404,
        ),
        ("DELETE", "/api/plugins/marketplaces/x", None, 404),
    ]
}

#[test]
fn only_an_unlocked_browser() {
    let (c, cookie) = core();
    let bearer = c.bearer();
    let locked = sign_in(&c);
    let r = browser(&c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body, status) in requests() {
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            c.req(method, path, &headers, body)
        };
        let token = ("Authorization", bearer.as_str());
        for (auth, status, code) in [
            (vec![], 401, "UNAUTHORIZED"),
            (vec![VIA], 401, "UNAUTHORIZED"),
            (vec![token], 403, "BROWSER_ONLY"),
            (vec![token, ("X-Alweice-Via", "evil")], 403, "BROWSER_ONLY"),
            (vec![token, VIA, VIA], 403, "BROWSER_ONLY"),
            (vec![("Cookie", locked.as_str())], 423, "LOCKED"),
        ] {
            assert_error(&send(&auth), status, code);
        }
        for auth in [vec![token, VIA], vec![("Cookie", cookie.as_str())]] {
            let r = send(&auth);
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
    }

    // One that would work starts nothing.
    let body = r#"{"url":"file:///no/such/repo"}"#;
    let token = ("Authorization", bearer.as_str());
    for auth in [vec![], vec![token], vec![("Cookie", locked.as_str())]] {
        let mut headers = auth;
        headers.push(JSON);
        let r = c.req("POST", MARKETPLACES, &headers, Some(body));
        assert!([401, 403, 423].contains(&r.status), "{}", r.body);
        assert!(!r.body.contains("job"), "{}", r.body);
    }
    assert!(jobs(&c, &cookie).is_empty());
}

/// `path` of machine `m1`.
fn there(path: &str) -> String {
    path.replacen("/api/", "/api/machines/m1/api/", 1)
}

#[test]
fn another_machines_plugins() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for path in [
        "/api/plugins",
        "/api/plugins/jobs",
        "/api/%70lugins",
        "/api/%70lugins/jobs",
        "/api/plugins%2Fjobs",
    ] {
        let r = with_token(&a, "GET", &there(path), None);
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    for (method, path, body) in [
        ("GET", "/api/plugins", None),
        ("GET", "/api/plugins/jobs", None),
        ("POST", "/api/plugins/marketplaces", Some("{}")),
        ("POST", "/api/plugins/marketplaces/x/refresh", Some("{}")),
        ("DELETE", "/api/plugins/marketplaces/x", None),
    ] {
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            a.req(method, &there(path), &headers, body)
        };
        let token = ("Authorization", bearer.as_str());
        for auth in [vec![token], vec![token, VIA]] {
            assert_error(&send(&auth), 403, "BROWSER_ONLY");
        }
        let seen = remote.seen();
        assert!(
            !seen.iter().any(|s| s.path == path && s.method == method),
            "{method} {path}"
        );
        let r = send(&[("Cookie", &cookie), ("X-Alweice-Via", "evil")]);
        assert_eq!(r.status, 200, "{method} {path}: {}", r.body);
        let mut seen = remote.seen_at(path);
        seen.retain(|s| s.method == method);
        assert_eq!(seen.len(), 1, "{method} {path}");
        let via: Vec<&str> = seen[0]
            .headers
            .iter()
            .filter(|(k, _)| k == "x-alweice-via")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(via, ["browser"], "{method} {path}");
        assert_eq!(seen[0].header("cookie"), None);
    }
    // Only what the browser asked for: a path the token was refused at is not there twice.
    let asked = remote
        .seen()
        .iter()
        .filter(|s| s.path.contains("lugins"))
        .count();
    assert_eq!(asked, 5);
}

#[test]
fn a_machine_that_is_away() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.rt.block_on(
        a.machines()
            .disconnect(&"m1".to_string(), Reason::Disconnected),
    );
    let path = there("/api/plugins");
    let r = browser(&a, &cookie, "GET", &path, None);
    assert_error(&r, 503, "MACHINE_OFFLINE");

    connect_route(&a, "m1", Route::Incompatible);
    let r = browser(&a, &cookie, "GET", &path, None);
    assert_error(&r, 409, "MACHINE_INCOMPATIBLE");
}

#[test]
fn adds_a_marketplace() {
    let (c, cookie) = core_with_waiting_git(|_| {});
    let repo = Repo::market(&c, "qa", &empty("qa-agent-skills"), &[("a.txt", "a")]);
    let id = started(&post_marketplace(&c, &cookie, &repo.url()));
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "add_marketplace", "plugin": null, "marketplace": null,
            "agent": null, "url": repo.url(), "state": "running", "step": "downloading",
            "error": null, "failures": [],
        })]
    );
    assert!(marketplaces(&c).is_empty());
    open(&c);
    assert_eq!(ended(&c, &cookie, &id), None);

    let added = marketplaces(&c);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["name"], "qa-agent-skills");
    assert_eq!(added[0]["url"], repo.url());
    assert_eq!(added[0]["refreshed"], common::START);
    let folder = plugins_dir(&c, "marketplaces").join(added[0]["id"].as_str().unwrap());
    assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "a");
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

#[test]
fn addresses_that_are_refused() {
    let (mut c, cookie) = core();
    let mut socket = events(&c);
    for body in ["[]", "{}", r#"{"url":5}"#, "x"] {
        let r = browser(&c, &cookie, "POST", MARKETPLACES, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    for url in ["", "x", "http://host.example/r", "--upload-pack=x", "C:\\x"] {
        let r = post_marketplace(&c, &cookie, url);
        assert_error(&r, 400, "BAD_URL");
        assert_eq!(
            r.json()["error"]["message"],
            "Enter a Git address or a GitHub owner/repo."
        );
    }
    let secret = "hunter2-Kp93xT";
    let r = post_marketplace(&c, &cookie, &format!("https://me:{secret}@host.example/r"));
    assert_error(&r, 400, "URL_HAS_SECRET");
    assert!(!r.body.contains(secret));

    c.db()
        .execute(
            "INSERT INTO plugin_marketplaces
                 (id, name, url, url_key, commit_id, refreshed_at, added_at)
             VALUES ('01A', 'one', 'https://github.com/owner/repo.git',
                     'github.com/owner/repo', 'c1', 1, 1)",
            [],
        )
        .unwrap();
    for url in ["owner/repo", "git@github.com:owner/repo.git"] {
        assert_error(&post_marketplace(&c, &cookie, url), 409, "ALREADY_ADDED");
    }
    assert!(jobs(&c, &cookie).is_empty());
    let told = sent(&c, &mut socket);
    assert!(!told.iter().any(|e| e["type"] == "plugins.changed"));
    assert_nowhere(&c, &told, secret);

    c.git = Some(PathBuf::new());
    c.restart();
    let cookie = sign_in(&c);
    let r = post_marketplace(&c, &cookie, "owner/other");
    assert_error(&r, 424, "GIT_NOT_FOUND");
    assert!(jobs(&c, &cookie).is_empty());
}

/// Adds the marketplace at `url`, which fails and leaves nothing: the failed job.
fn fails(c: &TestCore, cookie: &str, url: &str, code: &str) -> Value {
    let before = marketplaces(c);
    let id = started(&post_marketplace(c, cookie, url));
    let failed = ended(c, cookie, &id).unwrap_or_else(|| panic!("{url} was added"));
    assert_eq!(failed["error"]["code"], code, "{failed}");
    assert_eq!(failed["step"], Value::Null);
    assert_ne!(failed["error"]["message"], "");
    assert_eq!(marketplaces(c), before);
    assert!(names_in(&plugins_dir(c, "work")).is_empty(), "{code}");
    let folders = names_in(&plugins_dir(c, "marketplaces"));
    assert_eq!(folders.len(), before.len(), "{code}");
    failed
}

#[test]
fn adds_that_fail() {
    let (mut c, cookie) = core();
    // Nothing listens there.
    let failed = fails(
        &c,
        &cookie,
        "https://someone@127.0.0.1:1/r",
        "DOWNLOAD_FAILED",
    );
    assert_eq!(failed["url"], "https://127.0.0.1:1/r");
    let no_repo = file_url(&c.dir.path().join("none"));
    fails(&c, &cookie, &no_repo, "DOWNLOAD_FAILED");

    let plain = Repo::new(&c, "plain", &[("README.md", "x")]);
    fails(&c, &cookie, &plain.url(), "NOT_A_MARKETPLACE");
    let bad = Repo::market(&c, "bad", &json!({ "name": "bad" }), &[]);
    let failed = fails(&c, &cookie, &bad.url(), "BAD_MARKETPLACE");
    assert_eq!(
        failed["error"]["message"],
        "the marketplace has no list of plugins"
    );
    add(
        &c,
        &cookie,
        &Repo::market(&c, "one", &empty("qa"), &[]).url(),
    );
    let two = Repo::market(&c, "two", &empty("qa"), &[]);
    let failed = fails(&c, &cookie, &two.url(), "ALREADY_ADDED");
    assert_eq!(
        failed["error"]["message"],
        "A marketplace called qa is already added."
    );

    c.git = Some(waiting_git(&c, &gate(&c)));
    c.plugin_job_limit = Some(Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    fails(&c, &cookie, &two.url(), "TIMED_OUT");
}

#[test]
fn jobs_run_one_at_a_time() {
    let (c, cookie) = core_with_waiting_git(|_| {});
    let post = |url: &str| started(&post_marketplace(&c, &cookie, url));
    let states = || -> Vec<(String, String)> {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let jobs = jobs(&c, &cookie);
        jobs.iter()
            .map(|job| (text(&job["id"]), text(&job["state"])))
            .collect()
    };
    let missing = file_url(&c.dir.path().join("none"));
    let repo = Repo::market(&c, "two", &empty("two"), &[]);
    let first = post(&missing);
    assert_eq!(post(&missing), first);
    let second = post(&repo.url());
    // Another spelling of the same repository.
    assert_eq!(post(&format!("{}/", repo.url())), second);
    assert_ne!(first, second);
    assert_eq!(
        states(),
        [
            (first.clone(), "running".to_string()),
            (second.clone(), "waiting".to_string())
        ]
    );
    let waiting = job(&c, &cookie, &second).unwrap();
    assert_eq!(waiting["step"], Value::Null);
    open(&c);
    assert_eq!(ended(&c, &cookie, &second), None);
    assert_eq!(states(), [(first, "failed".to_string())]);
    assert_eq!(marketplaces(&c).len(), 1);
}

#[test]
fn a_job_that_times_out_lets_the_next_one_run() {
    let limit = Some(Duration::from_secs(8));
    let (c, cookie) = core_with_waiting_git(|c| c.plugin_job_limit = limit);
    let one = Repo::market(&c, "one", &empty("one"), &[]);
    let two = Repo::market(&c, "two", &empty("two"), &[]);
    let first = started(&post_marketplace(&c, &cookie, &one.url()));
    let second = started(&post_marketplace(&c, &cookie, &two.url()));
    let failed = ended(&c, &cookie, &first).unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    open(&c);
    assert_eq!(ended(&c, &cookie, &second), None);
    assert_eq!(marketplaces(&c)[0]["name"], "two");
}

#[test]
fn events_name_nothing() {
    let (c, cookie) = core_with_waiting_git(|_| {});
    let mut socket = events(&c);
    let repo = Repo::market(&c, "repo-Zq81", &empty("market-Jm27"), &[]);
    let missing = file_url(&c.dir.path().join("none-Yt52"));
    let first = started(&post_marketplace(&c, &cookie, &repo.url()));
    let second = started(&post_marketplace(&c, &cookie, &missing));
    open(&c);
    assert_eq!(ended(&c, &cookie, &first), None);
    assert!(ended(&c, &cookie, &second).is_some());
    // The job shows as ended just before the event goes out.
    let mut told = Vec::new();
    while told
        .iter()
        .filter(|e: &&Value| e["data"]["done"] == true)
        .count()
        < 2
    {
        told.push(next(&mut socket));
    }
    told.extend(sent(&c, &mut socket));
    told.retain(|e| e["type"] == "plugins.changed");
    let done: Vec<&Value> = told.iter().map(|e| &e["data"]).collect();
    let (no, yes) = (json!({ "done": false }), json!({ "done": true }));
    // Asked for twice; the first ends, the second starts and ends.
    assert_eq!(done, [&no, &no, &yes, &no, &yes]);
    for event in &told {
        assert_eq!(event["session"], Value::Null);
    }
    let text = serde_json::to_string(&told).unwrap();
    for name in ["Zq81", "Jm27", "Yt52", &first, &second] {
        assert!(!text.contains(name), "{name} in {text}");
    }
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    for name in ["Zq81", "Yt52"] {
        assert!(!log.contains(name), "{name} in {log}");
    }
}

#[test]
fn a_failure_is_kept_for_a_while() {
    let (c, cookie) = core_with(|c| c.plugin_job_keep = Some(Duration::from_secs(5)));
    let missing = file_url(&c.dir.path().join("none"));
    let first = started(&post_marketplace(&c, &cookie, &missing));
    assert!(ended(&c, &cookie, &first).is_some());
    let again = started(&post_marketplace(&c, &cookie, &missing));
    assert_ne!(again, first);
    assert_eq!(job(&c, &cookie, &first), None);
    assert!(ended(&c, &cookie, &again).is_some());
    wait_until("the failure to go", || jobs(&c, &cookie).is_empty());
}

#[test]
fn a_restart_cleans_up() {
    let (mut c, cookie) = core();
    let repo = Repo::market(&c, "qa", &empty("qa"), &[]);
    let id = add(&c, &cookie, &repo.url());
    fails(
        &c,
        &cookie,
        &file_url(&c.dir.path().join("none")),
        "DOWNLOAD_FAILED",
    );
    install(&c, &id, "jira", &[("skills/a/SKILL.md", "a")]);
    let index = store(&c).join(".claude-plugin").join("marketplace.json");
    fs::remove_file(&index).unwrap();
    for left in [
        plugins_dir(&c, "work").join("01OLD").join("new"),
        plugins_dir(&c, "marketplaces").join("01NOROW"),
        store(&c).join(".tmp-1"),
    ] {
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("x"), "x").unwrap();
    }
    c.restart();
    let cookie = sign_in(&c);
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
    assert_eq!(names_in(&plugins_dir(&c, "marketplaces")), [id]);
    assert_eq!(names_in(&store(&c)), [".claude-plugin", "plugins"]);
    let index: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(index["plugins"][0]["name"], "jira");
    let hub_id = hub_core::store::hub_id(&c.db()).unwrap().unwrap();
    let end = hub_id[hub_id.len() - 6..].to_lowercase();
    assert_eq!(index["name"], format!("alweice-hub-{end}"));
    let kept = store(&c).join("plugins/jira/skills/a/SKILL.md");
    assert_eq!(fs::read_to_string(kept).unwrap(), "a");
    assert!(jobs(&c, &cookie).is_empty());
}

#[test]
fn stopping_ends_a_download() {
    let mut git = PathBuf::new();
    let (mut c, cookie) = core_with(|c| {
        let script = CliScript {
            grandchild: true,
            stay_after_eof: true,
            ..CliScript::default()
        };
        git = write_recording_cli(c.dir.path(), "git", &script).unwrap();
        c.git = Some(git.clone());
    });
    started(&post_marketplace(&c, &cookie, "file:///some/repo"));
    let mut pids = Vec::new();
    wait_until("git to start", || {
        let Ok(run) = read_recording(&git) else {
            return false;
        };
        pids = vec![Some(run.pid), run.grandchild_pid];
        run.grandchild_pid.is_some()
    });
    c.restart();
    let platform = hub_platform::native();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    for pid in pids.into_iter().flatten() {
        while platform.is_alive(pid) {
            assert!(std::time::Instant::now() < deadline, "{pid} still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let cookie = sign_in(&c);
    assert!(jobs(&c, &cookie).is_empty());
    assert!(marketplaces(&c).is_empty());
}

fn refresh(c: &TestCore, cookie: &str, id: &str) -> Resp {
    let path = format!("{MARKETPLACES}/{id}/refresh");
    browser(c, cookie, "POST", &path, Some("{}"))
}

fn remove(c: &TestCore, cookie: &str, id: &str) -> Resp {
    browser(c, cookie, "DELETE", &format!("{MARKETPLACES}/{id}"), None)
}

#[test]
fn refreshes_a_marketplace() {
    let (mut c, cookie) = core();
    let repo = Repo::market(&c, "qa", &empty("qa"), &[("a.txt", "one")]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &id, "jira", &[("skills/a/SKILL.md", "a")]);
    let text = || {
        let folder = plugins_dir(&c, "marketplaces").join(&id);
        fs::read_to_string(folder.join("a.txt")).unwrap()
    };
    assert_error(&refresh(&c, &cookie, "01NOSUCH"), 404, "NOT_FOUND");
    let r = browser(
        &c,
        &cookie,
        "POST",
        &format!("{MARKETPLACES}/{id}/refresh"),
        Some("[]"),
    );
    assert_error(&r, 400, "BAD_REQUEST");

    // A new commit, and another name.
    repo.offer(&empty("renamed"));
    let commit = repo.commit(&[("a.txt", "two")]);
    c.clock.advance(60);
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(ended(&c, &cookie, &job), None);
    let now = json!([{
        "id": id, "name": "qa", "url": repo.url(), "commit": commit,
        "refreshed": common::START + 60,
    }]);
    assert_eq!(json!(marketplaces(&c)), now);
    assert_eq!(text(), "two");
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
    let installed = store(&c).join("plugins/jira/skills/a/SKILL.md");
    assert_eq!(fs::read_to_string(&installed).unwrap(), "a");

    // One that fails changes nothing.
    c.clock.advance(60);
    let away = repo.dir.with_extension("away");
    fs::rename(&repo.dir, &away).unwrap();
    let job = started(&refresh(&c, &cookie, &id));
    let failed = ended(&c, &cookie, &job).unwrap();
    assert_eq!(failed["error"]["code"], "DOWNLOAD_FAILED");
    assert_eq!(failed["kind"], "refresh");
    assert_eq!(failed["marketplace"], id.as_str());
    assert_eq!(failed["url"], Value::Null);
    assert_eq!(json!(marketplaces(&c)), now);
    assert_eq!(text(), "two");
    fs::rename(&away, &repo.dir).unwrap();
    repo.offer(&json!({ "name": "qa" }));
    let job = started(&refresh(&c, &cookie, &id));
    let failed = ended(&c, &cookie, &job).unwrap();
    assert_eq!(failed["error"]["code"], "BAD_MARKETPLACE");
    assert_eq!(json!(marketplaces(&c)), now);
    assert_eq!(text(), "two");
    assert_eq!(fs::read_to_string(&installed).unwrap(), "a");

    c.git = Some(PathBuf::new());
    c.restart();
    let cookie = sign_in(&c);
    let job = started(&refresh(&c, &cookie, &id));
    let failed = ended(&c, &cookie, &job).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "DOWNLOAD_FAILED", "message": "git not found" })
    );
}

#[test]
fn removes_a_marketplace() {
    let (c, cookie) = core_with_waiting_git(|_| {});
    open(&c);
    let repo = Repo::market(&c, "qa", &empty("qa"), &[]);
    let id = add(&c, &cookie, &repo.url());
    let other = Repo::market(&c, "other", &empty("other"), &[]);
    let other = add(&c, &cookie, &other.url());
    assert_error(&remove(&c, &cookie, "01NOSUCH"), 404, "NOT_FOUND");

    for name in ["jira", "jenkins"] {
        install(&c, &id, name, &[("skills/a/SKILL.md", "a")]);
    }
    let r = remove(&c, &cookie, &id);
    assert_error(&r, 409, "PLUGINS_INSTALLED");
    let error = &r.json()["error"];
    assert_eq!(error["detail"], "jenkins, jira");
    assert_eq!(
        error["message"],
        "Remove these plugins first: jenkins, jira"
    );
    fs::remove_dir_all(store(&c)).unwrap();

    fs::remove_file(gate(&c)).unwrap();
    let job = started(&refresh(&c, &cookie, &id));
    // The same one again, as long as it is not finished.
    assert_eq!(started(&refresh(&c, &cookie, &id)), job);
    let r = remove(&c, &cookie, &id);
    assert_error(&r, 409, "BUSY");
    assert_eq!(
        r.json()["error"]["message"],
        "This marketplace is busy. Try again in a moment."
    );
    open(&c);
    assert_eq!(ended(&c, &cookie, &job), None);

    let away = repo.dir.with_extension("away");
    fs::rename(&repo.dir, &away).unwrap();
    let job = started(&refresh(&c, &cookie, &id));
    assert!(ended(&c, &cookie, &job).is_some());
    assert_eq!(names_in(&plugins_dir(&c, "marketplaces")).len(), 2);
    let r = remove(&c, &cookie, &id);
    assert_eq!((r.status, r.body.as_str()), (204, ""));
    let left = marketplaces(&c);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], other.as_str());
    assert_eq!(names_in(&plugins_dir(&c, "marketplaces")), [other]);
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
    // Its failed job went with it.
    assert!(jobs(&c, &cookie).is_empty());
    assert_error(&remove(&c, &cookie, &id), 404, "NOT_FOUND");
}
