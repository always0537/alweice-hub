//! `/api/plugins*` (PRD-53). Marketplaces are Git repositories on this machine
//! (`common::plugins`); no real CLI and no real account is ever touched. Another machine is a
//! fake (`common::remote`).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, connect_route, route_to, with_token};
use common::plugins::{
    CHECK, INSTALLED, JOBS, LIST, MARKETPLACES, Repo, SKILL, VIA, add, agent, assert_error, core,
    core_with, core_with_agents, core_with_waiting_git, ended, events, file_url, found, gate,
    install, job, jobs, list, marketplaces, names_in, open, outside, own, plugins_dir,
    post_marketplace, refresh, row, sent, started, states, store, waiting_git,
};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, files_under, next, sign_in};
use hub_agent::plugins::Found;
use hub_core::machines::{Reason, Route};
use hub_platform::dir_key;
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};

/// A marketplace called `name` that offers nothing.
fn empty(name: &str) -> Value {
    json!({ "name": name, "plugins": [] })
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

/// Every endpoint: method, path, body, and what a browser gets.
fn requests() -> Vec<(&'static str, &'static str, Option<&'static str>, u16)> {
    vec![
        ("GET", LIST, None, 200),
        ("GET", JOBS, None, 200),
        ("GET", "/api/plugins/outside/x", None, 404),
        (
            "PUT",
            "/api/plugins/project",
            Some(r#"{"project":"x","kind":"claude","plugin":"x","on":true}"#),
            404,
        ),
        ("POST", CHECK, Some("{}"), 202),
        // Allowed, and then refused: the test starts no download.
        ("POST", MARKETPLACES, Some(r#"{"url":"-x"}"#), 400),
        (
            "POST",
            "/api/plugins/marketplaces/x/refresh",
            Some("{}"),
            404,
        ),
        ("DELETE", "/api/plugins/marketplaces/x", None, 404),
        (
            "POST",
            INSTALLED,
            Some(r#"{"marketplace":"x","plugin":"x"}"#),
            404,
        ),
        (
            "PUT",
            "/api/plugins/installed/x/agents/x",
            Some(r#"{"on":true}"#),
            404,
        ),
        ("DELETE", "/api/plugins/installed/x", None, 404),
        ("POST", "/api/plugins/installed/x/update", Some("{}"), 404),
        (
            "POST",
            "/api/plugins/installed/x/agents/x/settle",
            Some("{}"),
            404,
        ),
        (
            "POST",
            "/api/plugins/move",
            Some(r#"{"marketplace":"x","plugin":"x","agents":[]}"#),
            404,
        ),
        (
            "POST",
            "/api/plugins/move",
            Some(r#"{"marketplace":"x","plugin":"x","agents":["x"],"project":"x"}"#),
            404,
        ),
        ("GET", "/api/plugins/sessions/x", None, 404),
        (
            "PUT",
            "/api/plugins/sessions/x/x",
            Some(r#"{"on":true}"#),
            404,
        ),
    ]
}

#[test]
fn only_an_unlocked_browser() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let market =
        json!({ "name": "qa-Zq81", "plugins": [{ "name": "jira-Zq81", "source": "./x" }] });
    add(&c, &cookie, &Repo::market(&c, "qa", &market, &[]).url());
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
            let r = send(&auth);
            assert_error(&r, status, code);
            assert!(!r.body.contains("Zq81"), "{}", r.body);
        }
        for auth in [vec![token, VIA], vec![("Cookie", cookie.as_str())]] {
            let r = send(&auth);
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
    }

    // Those that would work start nothing, and no agent is asked.
    let market = json!({ "name": "good", "plugins": [
        { "name": "good", "source": "./good" }, { "name": "there", "source": "./there" },
    ] });
    let files = [
        ("good/skills/a/SKILL.md", SKILL),
        ("there/skills/a/SKILL.md", "Another way"),
    ];
    let repo = Repo::market(&c, "good", &market, &files);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &id, "there", &[("skills/a/SKILL.md", SKILL)]);
    let switch = format!("{INSTALLED}/there/agents/{}", ids[0]);
    let settle = format!("{switch}/settle");
    let outside = format!("/api/plugins/outside/{}", ids[0]);
    let good = json!({ "marketplace": id, "plugin": "good" }).to_string();
    let insert = "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                  VALUES ('s1', ?1, 'a1', ?2, 'x', 1)";
    let cwd = c.home().to_string_lossy().into_owned();
    c.db().execute(insert, [&ids[0], &cwd]).unwrap();
    fake.put("claude", own("good", Some("good"), "1.0.0", true));
    let to_move = json!({ "marketplace": id, "plugin": "good", "agents": ids }).to_string();
    let move_from_project = json!({ "marketplace": id, "plugin": "good", "agents": ids,
                                    "project": dir_key(&c.home()) });
    let move_from_project = move_from_project.to_string();
    let in_project = json!({ "project": dir_key(&c.home()), "kind": "claude",
                             "plugin": "there", "on": false });
    let in_project = in_project.to_string();
    let calls = fake.calls();
    let token = ("Authorization", bearer.as_str());
    for (method, path, body) in [
        (
            "POST",
            MARKETPLACES,
            Some(r#"{"url":"file:///no/such/repo"}"#),
        ),
        ("POST", INSTALLED, Some(good.as_str())),
        ("PUT", &switch, Some(r#"{"on":true}"#)),
        ("DELETE", "/api/plugins/installed/there", None),
        ("POST", "/api/plugins/installed/there/update", Some("{}")),
        ("POST", &settle, Some("{}")),
        ("POST", "/api/plugins/move", Some(&to_move)),
        ("POST", "/api/plugins/move", Some(&move_from_project)),
        ("GET", LIST, None),
        ("PUT", "/api/plugins/project", Some(in_project.as_str())),
        ("GET", &outside, None),
        ("GET", "/api/plugins/sessions/s1", None),
        (
            "PUT",
            "/api/plugins/sessions/s1/there",
            Some(r#"{"on":false}"#),
        ),
    ] {
        for auth in [vec![], vec![token], vec![("Cookie", locked.as_str())]] {
            let mut headers = auth;
            headers.push(JSON);
            let r = c.req(method, path, &headers, body);
            assert!([401, 403, 423].contains(&r.status), "{}", r.body);
            assert!(!r.body.contains("job"), "{}", r.body);
        }
    }
    assert!(jobs(&c, &cookie).is_empty());
    assert_eq!(fake.calls(), calls);
    let set = "SELECT count(*) FROM project_switches";
    let count = || -> i64 { c.db().query_row(set, [], |r| r.get(0)).unwrap() };
    assert_eq!(count(), 0);
    let body = Some(r#"{"on":false}"#);
    let r = browser(&c, &cookie, "PUT", "/api/plugins/sessions/s1/there", body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(count(), 1);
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
        "/api/plugins/jobs",
        "/api/plugins/hub",
        "/api/plugins/outside/x",
        "/api/%70lugins/hub",
        "/api/%70lugins/jobs",
        "/api/plugins%2Fjobs",
    ] {
        let r = with_token(&a, "GET", &there(path), None);
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    for (method, path, body) in [
        ("GET", "/api/plugins/jobs", None),
        ("GET", "/api/plugins/hub", None),
        ("GET", "/api/plugins/outside/x", None),
        ("POST", CHECK, Some("{}")),
        ("POST", "/api/plugins/marketplaces", Some("{}")),
        ("POST", "/api/plugins/marketplaces/x/refresh", Some("{}")),
        ("DELETE", "/api/plugins/marketplaces/x", None),
        ("POST", INSTALLED, Some("{}")),
        ("PUT", "/api/plugins/installed/x/agents/x", Some("{}")),
        ("DELETE", "/api/plugins/installed/x", None),
        ("POST", "/api/plugins/installed/x/update", Some("{}")),
        (
            "POST",
            "/api/plugins/installed/x/agents/x/settle",
            Some("{}"),
        ),
        ("POST", "/api/plugins/move", Some("{}")),
        ("GET", "/api/plugins/sessions/x", None),
        ("PUT", "/api/plugins/sessions/x/x", Some("{}")),
        ("PUT", "/api/plugins/project", Some("{}")),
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
    assert_eq!(asked, 16);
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
    let path = there(LIST);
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
            "agent": null, "project": null, "url": repo.url(), "state": "running",
            "step": "downloading",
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
    assert_eq!(list(&c, &cookie)["marketplaces"][0]["id"], added[0]["id"]);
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
fn removing_a_marketplace_is_told() {
    let (c, cookie) = core_with_waiting_git(|_| {});
    open(&c);
    let repo = Repo::market(&c, "repo-Zq81", &empty("market-Jm27"), &[]);
    let id = add(&c, &cookie, &repo.url());
    let mut socket = events(&c);
    // What adding it sent; the last one may still be on its way.
    while next(&mut socket)["data"]["done"] != true {}
    let mut told = || {
        let mut told = sent(&c, &mut socket);
        told.retain(|e| e["type"] == "plugins.changed");
        told
    };

    assert_error(&remove(&c, &cookie, "01NOSUCH"), 404, "NOT_FOUND");
    install(&c, &id, "jira", &[("skills/a/SKILL.md", "a")]);
    assert_error(&remove(&c, &cookie, &id), 409, "PLUGINS_INSTALLED");
    assert_eq!(told(), [] as [Value; 0]);
    fs::remove_dir_all(store(&c)).unwrap();

    fs::remove_file(gate(&c)).unwrap();
    let job = started(&refresh(&c, &cookie, &id));
    // The refresh's own.
    assert_eq!(told().len(), 1);
    assert_error(&remove(&c, &cookie, &id), 409, "BUSY");
    assert_eq!(told(), [] as [Value; 0]);
    open(&c);
    assert_eq!(ended(&c, &cookie, &job), None);
    wait_until("the refresh to be told", || !told().is_empty());

    assert_eq!(remove(&c, &cookie, &id).status, 204);
    let told = told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["data"], json!({ "done": true }));
    assert_eq!(told[0]["session"], Value::Null);
    let text = told[0].to_string();
    for name in ["Zq81", "Jm27", &id] {
        assert!(!text.contains(name), "{name} in {text}");
    }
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

#[test]
fn the_whole_list() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let market = json!({
        "name": "qa-agent-skills",
        "plugins": [
            { "name": "jira", "source": "./plugins/jira", "description": "of the entry" },
            { "name": "far", "description": "Far away",
              "source": { "source": "github", "repo": "owner/far" } },
        ],
    });
    let files = [
        (
            "plugins/jira/.claude-plugin/plugin.json",
            r#"{"name":"jira","version":"1.12.1","description":"Look at Jira"}"#,
        ),
        ("plugins/jira/skills/a/SKILL.md", SKILL),
        ("plugins/jira/skills/b/SKILL.md", "Say $ARGUMENTS"),
        (
            "plugins/jira/.mcp.json",
            r#"{"jira":{"command":"secret-program"}}"#,
        ),
    ];
    let repo = Repo::market(&c, "qa", &market, &files);
    let id = add(&c, &cookie, &repo.url());
    fake.put("claude", found("jenkins", false, true));
    let missing = file_url(&c.dir.path().join("none"));
    let job = started(&post_marketplace(&c, &cookie, &missing));
    let failed = ended(&c, &cookie, &job).unwrap();

    assert_eq!(
        list(&c, &cookie),
        json!({
            "git": true,
            "agents": [{ "id": ids[0], "name": "A", "kind": "claude", "kindName": "Claude Code",
                         "available": true, "reason": null }],
            "marketplaces": [{ "id": id, "name": "qa-agent-skills", "url": repo.url(),
                               "refreshedAt": "2027-01-15T08:00:00Z", "error": null }],
            "plugins": [
                { "marketplace": id, "name": "jira", "description": "Look at Jira",
                  "version": "1.12.1", "skills": 2, "mcpServers": 1, "claudeOnlyText": true,
                  "install": "yes", "extras": [], "installed": false,
                  "update": null, "updateError": null, "removing": null,
                  "agents": [{ "id": ids[0], "state": "unknown", "pending": null }] },
                { "marketplace": id, "name": "far", "description": "Far away",
                  "version": null, "skills": null, "mcpServers": null, "claudeOnlyText": null,
                  "install": "unchecked", "extras": [], "installed": false,
                  "update": null, "updateError": null, "removing": null,
                  "agents": [{ "id": ids[0], "state": "unknown", "pending": null }] },
            ],
            "jobs": [failed],
            "checks": [],
            "projects": [],
        })
    );
}

/// It asked every agent before it answered.
#[test]
fn the_old_list_is_gone() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let r = browser(&c, &cookie, "GET", "/api/plugins", None);
    assert_error(&r, 404, "NOT_FOUND");
    assert!(fake.calls().is_empty());
}

#[test]
fn nothing_is_there() {
    let (mut c, cookie) = core();
    let empty = |git: bool| {
        json!({ "git": git, "agents": [], "marketplaces": [], "plugins": [],
                "jobs": [], "checks": [], "projects": [] })
    };
    assert_eq!(list(&c, &cookie), empty(true));
    agent(&c, "claude", "A", None);
    c.no_home = true;
    c.git = Some(PathBuf::new());
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(list(&c, &cookie), empty(false));
}

#[test]
fn why_a_plugin_cannot_be_installed() {
    let (c, cookie) = core();
    let plugin = |name: &str| json!({ "name": name, "source": format!("./plugins/{name}") });
    let with = |name: &str, field: &str, value: Value| {
        let mut plugin = plugin(name);
        plugin[field] = value;
        plugin
    };
    let github = |name: &str| {
        json!({ "name": name, "description": "Far",
                "source": { "source": "github", "repo": "owner/far" } })
    };
    let mut both = with("needs-both", "userConfig", json!({ "token": {} }));
    both["dependencies"] = json!(["other"]);
    let mut all = with("needs-all", "dependencies", json!(["other"]));
    all["hooks"] = json!({ "Stop": [] });
    let market = json!({
        "name": "qa",
        "plugins": [
            plugin("good"),
            github("far"),
            plugin("with-agents"),
            with("needs-settings", "userConfig", json!({ "token": {} })),
            with("needs-others", "dependencies", json!(["other"])),
            both,
            all,
            plugin("empty"),
            { "name": "npm", "source": { "source": "npm", "package": "x" }, "description": "N" },
            plugin("broken"),
            plugin("missing"),
            plugin("Taken"),
            github("taken-far"),
        ],
    });
    let mut files: Vec<(String, &str)> = [
        "good",
        "with-agents",
        "needs-settings",
        "needs-others",
        "needs-both",
        "needs-all",
        "broken",
        "Taken",
    ]
    .iter()
    .map(|name| (format!("plugins/{name}/skills/a/SKILL.md"), SKILL))
    .collect();
    files.push(("plugins/with-agents/agents/x.md".into(), "x"));
    files.push(("plugins/empty/README.md".into(), "x"));
    files.push(("plugins/broken/.claude-plugin/plugin.json".into(), "{"));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let repo = Repo::market(&c, "qa", &market, &files);
    let id = add(&c, &cookie, &repo.url());
    for name in ["taken", "taken-far"] {
        install(&c, "01ANOTHER", name, &[("skills/a/SKILL.md", SKILL)]);
    }

    let listed = list(&c, &cookie);
    for (name, install, extras) in [
        ("good", "yes", json!([])),
        ("far", "unchecked", json!([])),
        ("with-agents", "extras", json!(["agents"])),
        ("needs-settings", "settings", json!(["settings"])),
        ("needs-others", "dependencies", json!(["dependencies"])),
        (
            "needs-both",
            "dependencies",
            json!(["settings", "dependencies"]),
        ),
        ("needs-all", "extras", json!(["hooks", "dependencies"])),
        ("empty", "empty", json!([])),
        ("npm", "source", json!([])),
        ("broken", "unreadable", json!([])),
        ("missing", "unreadable", json!([])),
        ("Taken", "same_name", json!([])),
    ] {
        let row = row(&listed, name);
        assert_eq!(row["install"], install, "{row}");
        assert_eq!(row["extras"], extras, "{row}");
        assert_eq!(row["installed"], false, "{row}");
        let unknown = ["unchecked", "source", "unreadable"].contains(&install);
        for field in ["skills", "mcpServers", "claudeOnlyText"] {
            assert_eq!(row[field].is_null(), unknown, "{field} of {row}");
        }
    }
    assert_eq!(row(&listed, "npm")["description"], "N");
    let all = listed["plugins"].as_array().unwrap();
    let far = |row: &&Value| row["name"] == "taken-far" && row["marketplace"] == id.as_str();
    assert_eq!(all.iter().find(far).unwrap()["install"], "same_name");
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(
        log.contains("plugin broken of qa cannot be read: "),
        "{log}"
    );

    let check = |commit: &str, result: Value| {
        c.db()
            .execute(
                "INSERT OR REPLACE INTO plugin_checks (marketplace_id, plugin, commit_id, result)
                 VALUES (?1, 'far', ?2, ?3)",
                [&id, commit, &result.to_string()],
            )
            .unwrap();
        row(&list(&c, &cookie), "far")
    };
    let mut result = json!({
        "extras": [], "version": "1.0.0", "skills": 3,
        "mcp": { "one": { "command": "secret-program" }, "two": {} }, "claudeOnlyText": true,
    });
    let commit = marketplaces(&c)[0]["commit"].as_str().unwrap().to_string();
    let checked = check(&commit, result.clone());
    assert_eq!(
        checked,
        json!({
            "marketplace": id, "name": "far", "description": "Far", "version": "1.0.0",
            "skills": 3, "mcpServers": 2, "claudeOnlyText": true, "install": "yes",
            "extras": [], "installed": false, "update": null, "updateError": null,
            "agents": [], "removing": null,
        })
    );
    result["extras"] = json!(["agents"]);
    let checked = check(&commit, result.clone());
    assert_eq!(checked["install"], "extras");
    assert_eq!(checked["extras"], json!(["agents"]));
    assert_eq!(check("another", result)["install"], "unchecked");
}

#[test]
fn the_state_in_each_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let names = [
        "on", "off", "both", "out-on", "out-off", "left", "mcp", "mcp-on", "mcp-off", "plain",
    ];
    let offered: Vec<Value> = names
        .iter()
        .flat_map(|name| [name.to_string(), format!("in-{name}")])
        .map(|name| json!({ "name": name, "source": "./all" }))
        .chain([json!({ "name": "far", "source": { "source": "github", "repo": "o/far" } })])
        .collect();
    let mcp = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
    let repo = Repo::market(
        &c,
        "qa",
        &json!({ "name": "qa", "plugins": offered }),
        &[("all/skills/a/SKILL.md", SKILL), ("all/.mcp.json", mcp)],
    );
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        let mut files = vec![("skills/a/SKILL.md", SKILL)];
        if name.starts_with("mcp") {
            files.push((".mcp.json", mcp));
        }
        install(&c, &id, &format!("in-{name}"), &files);
    }
    for name in ["on", "in-on"] {
        fake.put("claude", found(name, true, true));
    }
    fake.put("claude", found("in-off", true, false));
    fake.put("claude", found("in-mcp-on", true, true));
    fake.put("claude", found("in-mcp-off", true, false));
    // Its own, next to someone else's.
    fake.put("claude", found("in-both", false, true));
    fake.put("claude", found("in-both", true, false));
    fake.put("claude", found("both", false, false));
    fake.put("claude", found("both", true, true));
    for name in ["out-on", "in-out-on"] {
        fake.put("claude", found(name, false, true));
    }
    for name in ["out-off", "in-out-off"] {
        fake.put("claude", found(name, false, false));
    }
    fake.put("claude", found("left", true, true));

    // What the Hub has set is what the agents had when they were asked, and each gets what it lacks.
    let theirs = |agent: usize| {
        let answer = outside(&c, &cookie, &ids[agent]);
        assert_eq!(answer["error"], Value::Null);
        let rows = answer["plugins"].as_array().unwrap().clone();
        let text = |row: &Value| {
            let on = if row["enabled"] == true { "on" } else { "off" };
            let [name, kind] = ["name", "kind"].map(|key| row[key].as_str().unwrap());
            format!("{name} {kind} {on}")
        };
        rows.iter().map(text).collect::<Vec<_>>()
    };
    let own = [
        "both leftover on",
        "both own off",
        "in-both own on",
        "in-out-off own off",
        "in-out-on own on",
        "left leftover on",
        "on leftover on",
        "out-off own off",
        "out-on own on",
    ];
    assert_eq!(theirs(0), own);
    assert_eq!(theirs(1), [""; 0]);
    wait_until("each to have what it lacks", || {
        jobs(&c, &cookie).is_empty() && fake.ours("codex", "in-plain") == Some(false)
    });

    let first = |list: &Value, name: &str| states(list, name)[0].clone();
    let other = |name: &str| match name.starts_with("in-") {
        true => "off",
        false => "unknown",
    };
    let listed = list(&c, &cookie);
    for (name, state) in [
        ("in-on", "on"),
        ("in-off", "off"),
        ("in-both", "off"),
        // Only someone else's is there, which is left alone.
        ("in-out-on", "unknown"),
        ("in-out-off", "unknown"),
        ("in-plain", "off"),
        ("in-mcp", "off"),
        ("in-mcp-on", "on"),
        ("in-mcp-off", "off"),
        // Not installed.
        ("on", "unknown"),
        ("left", "unknown"),
        ("both", "unknown"),
        ("out-on", "unknown"),
        ("out-off", "unknown"),
        ("plain", "unknown"),
        ("mcp", "unknown"),
        ("far", "unknown"),
    ] {
        assert_eq!(first(&listed, name), state, "{name}");
        // The other agent had none of them.
        assert_eq!(states(&listed, name)[1], other(name), "{name}");
    }
    assert_eq!(theirs(0), own);
    for (name, on) in [("in-on", true), ("in-off", false), ("in-both", false)] {
        assert_eq!(fake.ours("claude", name), Some(on), "{name}");
    }

    fake.cannot_use("claude", "odd");
    let commit = marketplaces(&c)[0]["commit"].as_str().unwrap().to_string();
    let result = json!({ "extras": [], "version": null, "skills": 1, "mcp": { "odd": {} },
                         "claudeOnlyText": false });
    c.db()
        .execute(
            "INSERT INTO plugin_checks (marketplace_id, plugin, commit_id, result)
             VALUES (?1, 'far', ?2, ?3)",
            [&id, &commit, &result.to_string()],
        )
        .unwrap();
    let listed = list(&c, &cookie);
    for (name, state) in [
        ("in-mcp", "cant_use"),
        // Also when it is there, on or off.
        ("in-mcp-on", "cant_use"),
        ("in-mcp-off", "cant_use"),
        ("mcp", "cant_use"),
        ("far", "cant_use"),
        // What the store holds counts, and it has no server there.
        ("in-plain", "off"),
        ("in-on", "on"),
        ("out-on", "cant_use"),
        ("left", "cant_use"),
    ] {
        assert_eq!(first(&listed, name), state, "{name}");
        assert_eq!(states(&listed, name)[1], other(name), "{name}");
    }

    // What is set does not depend on whether the agent can be read.
    fake.fail("claude", "list", "cannot read it");
    let answer = outside(&c, &cookie, &ids[0]);
    assert_eq!(answer, json!({ "error": "cannot read it", "plugins": [] }));
    let listed = list(&c, &cookie);
    assert_eq!(first(&listed, "in-on"), "on");
    assert_eq!(first(&listed, "out-on"), "cant_use");
    fs::remove_dir_all(c.bin()).unwrap();
    let listed = list(&c, &cookie);
    for name in ["in-on", "out-on"] {
        assert_eq!(states(&listed, name), ["unavailable", "unavailable"]);
    }
}

#[test]
fn one_agent_does_not_stop_the_others() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let repo = Repo::market(
        &c,
        "qa",
        &json!({ "name": "qa", "plugins": [{ "name": "jira", "source": "./jira" }] }),
        &[("jira/skills/a/SKILL.md", SKILL)],
    );
    let id = add(&c, &cookie, &repo.url());
    install(&c, &id, "jira", &[("skills/a/SKILL.md", SKILL)]);
    for kind in ["claude", "codex", "agy"] {
        fake.put(kind, found("jira", true, true));
    }

    // All three are asked before any of them answers.
    let held: Vec<_> = ["claude", "codex", "agy"]
        .iter()
        .map(|kind| fake.hold(kind, "list"))
        .collect();
    std::thread::scope(|s| {
        let asked = ids.iter().map(|id| {
            let path = format!("/api/plugins/outside/{id}");
            let cookie = [("Cookie", cookie.as_str())];
            s.spawn(move || common::req(c.port, "GET", &path, &cookie, None))
        });
        let asked: Vec<_> = asked.collect();
        wait_until("every agent to be asked", || fake.calls().len() == 3);
        held.iter().for_each(|permits| permits.add_permits(1));
        for answer in asked {
            let answer = answer.join().unwrap().json();
            assert_eq!(answer, json!({ "error": null, "plugins": [] }));
        }
    });
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "on", "on"]);
    held.iter().for_each(|permits| permits.add_permits(100));

    // Nobody is signed in: that does not matter.
    let agents = with_token(&c, "GET", "/api/agents", None).json();
    assert_eq!(agents["agents"][0]["status"], "not_signed_in");
    fake.fail("codex", "list", "codex said no to me@example.com");
    let folder = c.home().join(".claude-work");
    fs::create_dir(&folder).unwrap();
    agent(&c, "claude", "D", Some(&folder));
    fs::remove_dir(&folder).unwrap();
    for cli in fs::read_dir(c.bin()).unwrap() {
        let cli = cli.unwrap();
        if cli.file_name().to_string_lossy().starts_with("agy") {
            fs::remove_file(cli.path()).unwrap();
        }
    }
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('01E', 'newer', NULL, '', 'E', 'e')",
            [],
        )
        .unwrap();

    let listed = list(&c, &cookie);
    let agents = with_token(&c, "GET", "/api/agents", None).json();
    let hint = |at: usize| agents["agents"][at]["hint"].clone();
    let expected = [
        ("A", true, Value::Null),
        ("B", true, Value::Null),
        ("C", false, hint(2)),
        ("D", false, hint(3)),
        ("E", false, hint(4)),
    ];
    let shown = listed["agents"].as_array().unwrap();
    assert_eq!(shown.len(), expected.len());
    for (agent, (name, available, reason)) in shown.iter().zip(expected) {
        assert_eq!(agent["name"], name);
        assert_eq!(agent["available"], available, "{agent}");
        assert_eq!(agent["reason"], reason, "{agent}");
        assert_eq!(agent["reason"].is_null(), available, "{agent}");
    }
    assert_eq!(
        states(&listed, "jira"),
        ["on", "on", "unavailable", "unavailable", "unavailable"]
    );
    let answers = [
        (0, Value::Null),
        (1, json!("codex said no to [email]")),
        (2, hint(2)),
    ];
    for (agent, error) in answers {
        assert_eq!(outside(&c, &cookie, &ids[agent])["error"], error);
    }
}

#[test]
fn an_installed_plugin_stays_listed() {
    let (c, cookie) = core();
    let jira = json!({ "name": "jira", "source": "./jira" });
    let other = json!({ "name": "other", "source": "./other" });
    let market = |plugins: Value| json!({ "name": "qa", "plugins": plugins });
    let manifest = |version: &str| json!({ "name": "jira", "version": version }).to_string();
    let files = [
        ("jira/.claude-plugin/plugin.json", &*manifest("1.0.0")),
        ("jira/skills/a/SKILL.md", SKILL),
        ("other/skills/a/SKILL.md", SKILL),
    ];
    let repo = Repo::market(&c, "qa", &market(json!([jira, other])), &files);
    let id = add(&c, &cookie, &repo.url());
    install(
        &c,
        &id,
        "jira",
        &[
            (".claude-plugin/plugin.json", &*manifest("1.0.0")),
            ("skills/a/SKILL.md", SKILL),
        ],
    );
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    assert_eq!(row(&listed, "other")["installed"], false);

    // A new version has more, also what cannot be installed.
    repo.commit(&[
        ("jira/.claude-plugin/plugin.json", &manifest("2.0.0")),
        ("jira/skills/b/SKILL.md", "Say $ARGUMENTS"),
        ("jira/agents/x.md", "x"),
    ]);
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(ended(&c, &cookie, &job), None);
    let now = row(&list(&c, &cookie), "jira");
    assert_eq!(now["install"], "extras");
    assert_eq!(now["extras"], json!(["agents"]));
    let as_installed = |row: &Value| {
        assert_eq!(row["marketplace"], id.as_str());
        assert_eq!(row["installed"], true);
        assert_eq!(row["version"], "1.0.0");
        assert_eq!(row["skills"], 1);
        assert_eq!(row["mcpServers"], 0);
        assert_eq!(row["claudeOnlyText"], false);
    };
    as_installed(&now);

    repo.offer(&market(json!([other])));
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(ended(&c, &cookie, &job), None);
    let listed = list(&c, &cookie);
    as_installed(&row(&listed, "jira"));
    // After those the marketplace offers.
    assert_eq!(listed["plugins"][0]["name"], "other");
    assert_eq!(listed["plugins"][1]["name"], "jira");
}

#[test]
fn installed_outside_the_hub() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let offered =
        ["jira", "jenkins", "slack"].map(|name| json!({ "name": name, "source": "./all" }));
    let repo = Repo::market(
        &c,
        "qa",
        &json!({ "name": "qa", "plugins": offered }),
        &[("all/skills/a/SKILL.md", SKILL)],
    );
    let id = add(&c, &cookie, &repo.url());
    install(&c, &id, "slack", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("slack", true, true));
    fake.put("claude", found("jira", false, true));
    fake.put("claude", found("jenkins", true, false));
    fake.put("codex", found("jira", false, false));
    fake.put("codex", found("another", false, true));
    let other_hub = Found {
        from_other_hub: true,
        ..own("slack", Some("alweice-hub-zq81"), "1.0.0", true)
    };
    fake.put("codex", other_hub);

    let theirs = |kind: &str, name: &str, marketplace: &str, enabled: bool, blocked: &str| {
        json!({ "name": name, "marketplace": marketplace, "version": "1.0.0", "enabled": enabled,
                "kind": kind, "project": false, "move": null, "blocked": blocked, "extras": [] })
    };
    assert_eq!(
        outside(&c, &cookie, &ids[0]),
        json!({ "error": null, "plugins": [
            theirs("leftover", "jenkins", "alweice-hub-test", false, "leftover"),
            theirs("own", "jira", "elsewhere", true, "no_marketplace"),
        ] })
    );
    assert_eq!(
        outside(&c, &cookie, &ids[1]),
        json!({ "error": null, "plugins": [
            theirs("own", "another", "elsewhere", true, "no_marketplace"),
            theirs("own", "jira", "elsewhere", false, "no_marketplace"),
            theirs("other_hub", "slack", "alweice-hub-zq81", true, "other_hub"),
        ] })
    );
    let listed = list(&c, &cookie);
    assert_eq!(states(&listed, "jira"), ["unknown", "unknown"]);
    assert_eq!(states(&listed, "jenkins"), ["unknown", "unknown"]);
    assert_eq!(states(&listed, "slack"), ["on", "unknown"]);
}

#[test]
fn a_marketplace_that_cannot_be_read() {
    let (c, cookie) = core();
    let market = |name: &str, plugin: &str| {
        let json = json!({ "name": name, "plugins": [{ "name": plugin, "source": "./x" }] });
        let repo = Repo::market(&c, name, &json, &[("x/skills/a/SKILL.md", SKILL)]);
        add(&c, &cookie, &repo.url())
    };
    let ids = [market("one", "jira"), market("two", "jenkins")];
    fs::remove_dir_all(plugins_dir(&c, "marketplaces").join(&ids[0])).unwrap();
    let listed = list(&c, &cookie);
    assert_eq!(listed["marketplaces"][0]["id"], ids[0].as_str());
    assert_eq!(
        listed["marketplaces"][0]["error"],
        "There is no .claude-plugin/marketplace.json."
    );
    assert_eq!(listed["marketplaces"][1]["error"], Value::Null);
    assert_eq!(listed["plugins"].as_array().unwrap().len(), 1);
    assert_eq!(row(&listed, "jenkins")["install"], "yes");

    // Downloading it again puts it back.
    let job = started(&refresh(&c, &cookie, &ids[0]));
    assert_eq!(ended(&c, &cookie, &job), None);
    let listed = list(&c, &cookie);
    assert_eq!(listed["marketplaces"][0]["error"], Value::Null);
    assert_eq!(row(&listed, "jira")["install"], "yes");
}

#[test]
fn reading_jobs_asks_no_agent() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    for _ in 0..20 {
        assert!(jobs(&c, &cookie).is_empty());
    }
    // Nor does the list.
    list(&c, &cookie);
    assert!(fake.calls().is_empty());
}

#[test]
fn a_commit_is_looked_into_once() {
    let (c, cookie) = core();
    let market = json!({ "name": "qa", "plugins": [{ "name": "jira", "source": "./jira" }] });
    let repo = Repo::market(&c, "qa", &market, &[("jira/skills/a/SKILL.md", SKILL)]);
    let id = add(&c, &cookie, &repo.url());
    let skills = || row(&list(&c, &cookie), "jira")["skills"].clone();
    assert_eq!(skills(), 1);
    let more = plugins_dir(&c, "marketplaces")
        .join(&id)
        .join("jira/skills/b");
    fs::create_dir(&more).unwrap();
    fs::write(more.join("SKILL.md"), SKILL).unwrap();
    assert_eq!(skills(), 1);

    for name in ["b", "c"] {
        repo.commit(&[(&format!("jira/skills/{name}/SKILL.md"), SKILL)]);
    }
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(ended(&c, &cookie, &job), None);
    assert_eq!(skills(), 3);
}
