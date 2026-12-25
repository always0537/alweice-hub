//! Whether an installed plugin has a newer version, and looking for one (PRD-55). Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, connect_to, eventually, with_token};
use common::plugins::{
    CHECK, INSTALLED, JOBS, MARKETPLACES, NotedGit, Repo, SKILL, VIA, add, assert_error, core,
    core_with_agents, core_with_agents_and, ended, events, install as put_in_store, jobs, list,
    marketplaces, names_in, plugins_dir, refresh, row, sent, started, states, store, write,
};
use common::{JSON, Resp, START, TestCore, next, sign_in, try_connect};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};

const MCP: &str = r#"{"mcpServers":{"one":{"command":"x"}}}"#;

/// A marketplace called `qa` offering each of `plugins` from the folder of its name.
fn offering(plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

fn manifest(version: &str) -> String {
    json!({ "version": version }).to_string()
}

/// `rel` in the plugin `name`, as [`offering`] has it.
fn at(name: &str, rel: &str) -> String {
    format!("{name}/{rel}")
}

const MANIFEST: &str = ".claude-plugin/plugin.json";

/// The marketplace `qa` with these plugins, each with one skill.
fn market(c: &TestCore, plugins: &[&str]) -> Repo {
    let files: Vec<String> = plugins
        .iter()
        .map(|name| at(name, "skills/a/SKILL.md"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|path| (path.as_str(), SKILL)).collect();
    Repo::market(c, "qa", &offering(plugins), &files)
}

/// Installs the plugin, which works.
fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    let id = started(&browser(c, cookie, "POST", INSTALLED, Some(&body)));
    assert_eq!(ended(c, cookie, &id), None, "{plugin}");
}

/// Downloads the marketplace again, which works.
fn refreshed(c: &TestCore, cookie: &str, id: &str) {
    let job = started(&refresh(c, cookie, id));
    assert_eq!(ended(c, cookie, &job), None);
}

fn update(c: &TestCore, cookie: &str, name: &str) -> Value {
    row(&list(c, cookie), name)["update"].clone()
}

fn newer(version: Value) -> Value {
    json!({ "version": version, "blocked": null, "extras": [], "addsMcpServers": 0 })
}

#[test]
fn says_there_is_a_newer_one() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["raised", "same", "none"];
    let repo = market(&c, &names);
    repo.commit(&[
        (&at("raised", MANIFEST), &manifest("1.12.1")),
        (&at("same", MANIFEST), &manifest("2.0.0")),
    ]);
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        install(&c, &cookie, &id, name);
        assert_eq!(update(&c, &cookie, name), Value::Null, "{name}");
    }
    repo.commit(&[
        (&at("raised", MANIFEST), &manifest("1.13.0")),
        (&at("same", "skills/a/SKILL.md"), "Another way"),
        (&at("none", "skills/a/SKILL.md"), "Another way"),
    ]);
    refreshed(&c, &cookie, &id);
    let listed = list(&c, &cookie);
    for (name, version) in [
        ("raised", json!("1.13.0")),
        ("same", json!("2.0.0")),
        ("none", Value::Null),
    ] {
        let row = row(&listed, name);
        assert_eq!(row["update"], newer(version), "{name}");
        assert_eq!(row["updateError"], Value::Null);
    }
    // What is shown is still the installed one.
    assert_eq!(row(&listed, "raised")["version"], "1.12.1");
}

#[test]
fn says_nothing_without_a_newer_one() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let repo = market(&c, &["kept", "bare", "away", "taken", "gone"]);
    repo.commit(&[(&at("kept", MANIFEST), &manifest("1.0.0"))]);
    let id = add(&c, &cookie, &repo.url());
    for name in ["kept", "bare", "gone"] {
        install(&c, &cookie, &id, name);
    }
    put_in_store(&c, "01ANOTHER", "taken", &[("skills/a/SKILL.md", "x")]);
    let changed = [
        (at("away", "skills/a/SKILL.md"), "Another way"),
        (at("taken", "skills/a/SKILL.md"), "Another way"),
        ("README.md".to_string(), "x"),
    ];
    let changed: Vec<(&str, &str)> = changed.iter().map(|(rel, x)| (&**rel, *x)).collect();
    repo.commit(&changed);
    repo.offer(&offering(&["kept", "bare", "away", "taken"]));
    refreshed(&c, &cookie, &id);
    let listed = list(&c, &cookie);
    for plugin in listed["plugins"].as_array().unwrap() {
        assert_eq!(plugin["update"], Value::Null, "{plugin}");
    }
    assert_eq!(row(&listed, "gone")["installed"], true);
}

#[test]
fn a_newer_one_that_cannot_be_installed() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["hooked", "asks", "emptied", "npm", "broken", "clash"];
    let repo = market(&c, &names);
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        install(&c, &cookie, &id, name);
    }
    let before = list(&c, &cookie);

    let mut offered = offering(&names);
    offered["plugins"][1]["userConfig"] = json!({ "token": {} });
    offered["plugins"][3]["source"] = json!({ "source": "npm", "package": "x" });
    offered["plugins"][5]["skills"] = json!("./more");
    fs::remove_dir_all(repo.dir.join("emptied/skills")).unwrap();
    repo.commit(&[
        (&at("hooked", "hooks/hooks.json"), "{}"),
        (&at("emptied", "README.md"), "x"),
        (&at("broken", MANIFEST), "{"),
        (&at("clash", "more/a/SKILL.md"), SKILL),
        (&at("clash", MANIFEST), &manifest("3.0.0")),
    ]);
    repo.offer(&offered);
    refreshed(&c, &cookie, &id);
    let listed = list(&c, &cookie);
    for (name, blocked, extras, version) in [
        ("hooked", "extras", json!(["hooks"]), Value::Null),
        ("asks", "settings", json!(["settings"]), Value::Null),
        ("emptied", "empty", json!([]), Value::Null),
        ("npm", "source", json!([]), Value::Null),
        ("broken", "unreadable", json!([]), Value::Null),
        ("clash", "unreadable", json!([]), json!("3.0.0")),
    ] {
        let now = row(&listed, name);
        assert_eq!(
            now["update"],
            json!({ "version": version, "blocked": blocked, "extras": extras,
                    "addsMcpServers": 0 }),
            "{name}"
        );
        let old = row(&before, name);
        for field in ["installed", "version", "skills", "mcpServers", "agents"] {
            assert_eq!(now[field], old[field], "{field} of {name}");
        }
        let kept = store(&c).join("plugins").join(name);
        let kept = fs::read_to_string(kept.join("skills/a/SKILL.md"));
        assert_eq!(kept.unwrap(), SKILL, "{name}");
    }
}

#[test]
fn counts_new_mcp_servers() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["more", "fewer", "changed"];
    let repo = market(&c, &names);
    let files = names.map(|name| at(name, ".mcp.json"));
    repo.commit(&files.each_ref().map(|path| (path.as_str(), MCP)));
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        install(&c, &cookie, &id, name);
    }
    repo.commit(&[
        (
            &files[0],
            r#"{"one":{"command":"x"},"two":{"command":"x"},"three":{"command":"x"}}"#,
        ),
        (&files[1], "{}"),
        (&files[2], r#"{"one":{"command":"y"}}"#),
    ]);
    refreshed(&c, &cookie, &id);
    for (name, adds) in names.iter().zip([2, 0, 0]) {
        let update = update(&c, &cookie, name);
        assert_eq!(update["blocked"], Value::Null, "{name}: {update}");
        assert_eq!(update["addsMcpServers"], adds, "{name}");
    }
}

#[test]
fn the_name_in_another_case() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    // The plugin is one skill: its name is in the paths too.
    let repo = Repo::market(&c, "qa", &offering(&["jira"]), &[("jira/SKILL.md", SKILL)]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "jira");
    let mut renamed = offering(&["JIRA"]);
    renamed["plugins"][0]["source"] = json!("./jira");
    repo.offer(&renamed);
    refreshed(&c, &cookie, &id);
    let now = row(&list(&c, &cookie), "jira");
    assert_eq!(now["installed"], true);
    assert_eq!(now["update"], Value::Null);
    repo.commit(&[("jira/SKILL.md", "Another way")]);
    refreshed(&c, &cookie, &id);
    assert_eq!(update(&c, &cookie, "jira"), newer(Value::Null));
}

#[test]
fn looks_only_once() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let repo = market(&c, &["same", "other"]);
    let id = add(&c, &cookie, &repo.url());
    for name in ["same", "other"] {
        install(&c, &cookie, &id, name);
    }
    repo.commit(&[(&at("other", "x.md"), "x")]);
    refreshed(&c, &cookie, &id);
    let looked = || ["same", "other"].map(|name| update(&c, &cookie, name));
    let first = looked();
    assert_eq!(first, [Value::Null, newer(Value::Null)]);
    let folder = plugins_dir(&c, "marketplaces").join(&id);
    write(&folder, "same/x.md", "x");
    fs::remove_file(folder.join("other/x.md")).unwrap();
    assert_eq!(looked(), first);
}

#[test]
fn files_left_in_the_store_are_no_update() {
    let (mut c, cookie, _, _) = core_with_agents(&["claude"]);
    let id = add(&c, &cookie, &market(&c, &["jira"]).url());
    install(&c, &cookie, &id, "jira");
    let folder = store(&c).join("plugins").join("jira");
    write(&folder, "skills/a/__pycache__/x.pyc", "x");
    write(&folder, "skills/a/SKILL.md", "Changed");
    assert_eq!(update(&c, &cookie, "jira"), Value::Null);
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(update(&c, &cookie, "jira"), Value::Null);
}

#[test]
fn a_plugin_packed_before_there_were_ids() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["bare", "versioned"];
    let repo = market(&c, &names);
    repo.commit(&[(&at("versioned", MANIFEST), &manifest("1.0.0"))]);
    let id = add(&c, &cookie, &repo.url());
    let markers = names.map(|name| {
        install(&c, &cookie, &id, name);
        let path = store(&c).join("plugins").join(name);
        let path = path.join(".alweice-hub.json");
        let mut marker: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        marker.as_object_mut().unwrap().remove("content").unwrap();
        let text = marker.to_string();
        fs::write(&path, &text).unwrap();
        (path, text)
    });
    let first = marketplaces(&c)[0]["commit"].clone();
    for name in names {
        assert_eq!(update(&c, &cookie, name), Value::Null, "{name}");
    }
    repo.commit(&[("README.md", "x")]);
    refreshed(&c, &cookie, &id);
    assert_ne!(marketplaces(&c)[0]["commit"], first);
    for name in names {
        assert_eq!(update(&c, &cookie, name), Value::Null, "{name}");
    }
    let changed = names.map(|name| at(name, "skills/a/SKILL.md"));
    repo.commit(&changed.each_ref().map(|path| (path.as_str(), "Another")));
    refreshed(&c, &cookie, &id);
    assert_eq!(update(&c, &cookie, "bare"), newer(Value::Null));
    assert_eq!(update(&c, &cookie, "versioned"), newer(json!("1.0.0")));
    for (path, text) in markers {
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
}

const DAY: i64 = 24 * 60 * 60;

/// Moves the clock; the cookie of a browser signed in then, as the one before is locked.
fn later(c: &TestCore, secs: i64) -> String {
    c.clock.advance(secs);
    sign_in(c)
}

fn post_check(c: &TestCore, cookie: &str) -> Resp {
    browser(c, cookie, "POST", CHECK, Some("{}"))
}

/// Asks for a check, as opening the window does.
fn check(c: &TestCore, cookie: &str) {
    let r = post_check(c, cookie);
    assert_eq!((r.status, r.body.as_str()), (202, ""));
}

fn checks(c: &TestCore, cookie: &str) -> Value {
    let r = browser(c, cookie, "GET", JOBS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["checks"].clone()
}

/// Waits until nothing is checked any more; what could not be.
fn when_checked(c: &TestCore, cookie: &str) -> Value {
    let mut now = Value::Null;
    eventually(Duration::from_secs(30), "the checks to end", || {
        now = checks(c, cookie);
        let mut all = now.as_array().unwrap().iter();
        all.all(|check| check["checking"] == false)
    });
    now
}

fn check_all(c: &TestCore, cookie: &str) -> Value {
    check(c, cookie);
    when_checked(c, cookie)
}

/// A core with one agent and a [`NotedGit`].
fn noted() -> (TestCore, String, NotedGit) {
    let mut git = None;
    let (c, cookie, _, _) = core_with_agents_and(&["claude"], |c| {
        let noted = NotedGit::new(c);
        c.git = Some(noted.path.clone());
        git = Some(noted);
    });
    (c, cookie, git.unwrap())
}

#[test]
fn checks_after_a_day() {
    let (c, cookie, git) = noted();
    let repo = market(&c, &["jira"]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "jira");
    let commit = repo.commit(&[(&at("jira", MANIFEST), &manifest("2.0.0"))]);
    let before = marketplaces(&c);
    let runs = git.runs();
    let told = || {
        let mut told = sent(&c, &mut events(&c));
        told.retain(|e| e["type"] == "plugins.changed");
        told.len()
    };

    let cookie = later(&c, DAY);
    let events = told();
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!(git.runs(), runs);
    assert_eq!(told(), events);
    assert_eq!(marketplaces(&c), before);
    assert_eq!(update(&c, &cookie, "jira"), Value::Null);

    let cookie = later(&c, 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    let after = &marketplaces(&c)[0];
    assert_eq!(after["commit"], commit);
    assert_eq!(after["refreshed"], START + DAY + 1);
    let listed = list(&c, &cookie);
    let refreshed_at = &listed["marketplaces"][0]["refreshedAt"];
    assert_eq!(refreshed_at, "2027-01-16T08:00:01Z");
    assert_eq!(row(&listed, "jira")["update"], newer(json!("2.0.0")));
    assert_eq!(git.downloads("qa"), 2);
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

#[test]
fn does_not_hold_up_the_jobs() {
    let (c, cookie, git) = noted();
    let repo = market(&c, &["jira", "other"]);
    let id = add(&c, &cookie, &repo.url());
    let agent = list(&c, &cookie)["agents"][0]["id"].clone();
    let cookie = later(&c, DAY + 1);
    git.hold();
    check(&c, &cookie);
    let checking = json!([{ "marketplace": id, "checking": true, "error": null }]);
    assert_eq!(checks(&c, &cookie), checking);
    assert_eq!(list(&c, &cookie)["checks"], checking);
    assert!(jobs(&c, &cookie).is_empty());

    install(&c, &cookie, &id, "jira");
    let path = format!("{INSTALLED}/jira/agents/{}", agent.as_str().unwrap());
    let r = browser(&c, &cookie, "PUT", &path, Some(r#"{"on":false}"#));
    assert_eq!(ended(&c, &cookie, &started(&r)), None);
    assert_eq!(states(&list(&c, &cookie), "jira"), ["off"]);

    // Asked for again, it is still the same check.
    wait_until("git to run", || git.runs().len() > 3);
    let runs = git.runs();
    check(&c, &cookie);
    assert_eq!(checks(&c, &cookie), checking);
    assert_eq!(git.runs(), runs);
    git.go();
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(git.downloads("qa"), 2);
}

#[test]
fn a_check_that_fails() {
    let (c, cookie, git) = noted();
    let repo = Repo::market(&c, "qa-Zq81", &offering(&["jira"]), &[]);
    repo.commit(&[("jira/skills/a/SKILL.md", SKILL)]);
    let id = add(&c, &cookie, &repo.url());
    let before = marketplaces(&c);
    let away = repo.dir.with_extension("away");
    fs::rename(&repo.dir, &away).unwrap();
    let downloads = || git.downloads("qa-Zq81");

    let cookie = later(&c, DAY + 1);
    let failed = check_all(&c, &cookie);
    let error = failed[0]["error"].as_str().unwrap();
    assert_ne!(error, "");
    let expected = json!([{ "marketplace": id, "checking": false, "error": error }]);
    assert_eq!(failed, expected);
    let listed = list(&c, &cookie);
    assert_eq!(listed["checks"], expected);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    assert_eq!(marketplaces(&c), before);
    assert_eq!(downloads(), 2);
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(!log.contains("Zq81"), "{log}");

    let cookie = later(&c, 3_599);
    assert_eq!(check_all(&c, &cookie), expected);
    assert_eq!(downloads(), 2);
    let cookie = later(&c, 1);
    assert_eq!(check_all(&c, &cookie)[0]["marketplace"], id.as_str());
    assert_eq!(downloads(), 3);

    fs::rename(&away, &repo.dir).unwrap();
    let cookie = later(&c, 3_600);
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!(downloads(), 4);

    // A refresh by hand does not wait for the hour to pass.
    fs::rename(&repo.dir, &away).unwrap();
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie).as_array().unwrap().len(), 1);
    fs::rename(&away, &repo.dir).unwrap();
    git.hold();
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(checks(&c, &cookie), json!([]));
    git.go();
    assert_eq!(ended(&c, &cookie, &job), None);
    assert_eq!(checks(&c, &cookie), json!([]));
    assert_eq!(downloads(), 6);
}

#[test]
fn a_check_that_comes_too_late() {
    let (c, cookie, git) = noted();
    let repo = market(&c, &["jira"]);
    let id = add(&c, &cookie, &repo.url());
    let cookie = later(&c, DAY + 1);
    git.hold();
    let runs = git.runs().len();
    check(&c, &cookie);
    wait_until("git to run", || git.runs().len() > runs);
    git.let_new_ones_run();
    let commit = repo.commit(&[("README.md", "refreshed")]);
    refreshed(&c, &cookie, &id);
    let now = marketplaces(&c);
    assert_eq!(now[0]["commit"], commit);
    // What the check gets is newer still; it does not matter which is.
    repo.commit(&[("README.md", "checked")]);
    git.go();
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(git.downloads("qa"), 3);
    assert_eq!(marketplaces(&c), now);
    let folder = plugins_dir(&c, "marketplaces").join(&id);
    assert_eq!(
        fs::read_to_string(folder.join("README.md")).unwrap(),
        "refreshed"
    );

    // Removed.
    let cookie = later(&c, DAY + 1);
    git.hold();
    let runs = git.runs().len();
    check(&c, &cookie);
    wait_until("git to run", || git.runs().len() > runs);
    let path = format!("{MARKETPLACES}/{id}");
    assert_eq!(browser(&c, &cookie, "DELETE", &path, None).status, 204);
    assert_eq!(checks(&c, &cookie), json!([]));
    git.go();
    let work = plugins_dir(&c, "work");
    wait_until("the check to end", || names_in(&work).is_empty());
    assert_eq!(git.downloads("qa"), 4);
    assert_eq!(checks(&c, &cookie), json!([]));
    assert!(marketplaces(&c).is_empty());
    assert!(names_in(&plugins_dir(&c, "marketplaces")).is_empty());
}

#[test]
fn a_check_that_is_cut_short() {
    let (mut c, cookie) = core();
    let id = add(&c, &cookie, &market(&c, &["jira"]).url());
    let before = marketplaces(&c);
    let git = NotedGit::new(&c);
    git.hold();
    c.git = Some(git.path.clone());
    c.plugin_job_limit = Some(Duration::from_secs(1));
    c.restart();
    let cookie = later(&c, DAY + 1);
    assert_eq!(
        check_all(&c, &cookie),
        json!([{ "marketplace": id, "checking": false, "error": "This took too long." }])
    );
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());

    // The core stops while git runs.
    let script = CliScript {
        grandchild: true,
        stay_after_eof: true,
        ..CliScript::default()
    };
    let endless = write_recording_cli(c.dir.path(), "git", &script).unwrap();
    c.git = Some(endless.clone());
    c.plugin_job_limit = None;
    c.restart();
    let cookie = sign_in(&c);
    check(&c, &cookie);
    let mut pids = Vec::new();
    wait_until("git to start", || {
        let Ok(run) = read_recording(&endless) else {
            return false;
        };
        pids = vec![Some(run.pid), run.grandchild_pid];
        run.grandchild_pid.is_some()
    });
    c.git = Some(git.path.clone());
    let runs = git.runs();
    c.restart();
    let platform = hub_platform::native();
    wait_until("git to end", || {
        pids.iter().flatten().all(|pid| !platform.is_alive(*pid))
    });
    // Nobody has opened the window since.
    let cookie = sign_in(&c);
    list(&c, &cookie);
    assert_eq!(checks(&c, &cookie), json!([]));
    assert_eq!(git.runs(), runs);
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
    assert_eq!(marketplaces(&c), before);
}

#[test]
fn tells_when_a_round_starts_and_ends() {
    let (mut c, cookie) = core();
    let names = ["one-Zq81", "two-Zq81"];
    let repos = names.map(|name| {
        let json = json!({ "name": name, "plugins": [] });
        Repo::market(&c, name, &json, &[])
    });
    for repo in &repos {
        add(&c, &cookie, &repo.url());
    }
    // The events start anew.
    c.restart();
    let cookie = later(&c, DAY + 1);
    let mut socket = events(&c);
    check(&c, &cookie);
    let mut told = Vec::new();
    while told
        .last()
        .is_none_or(|e: &Value| e["data"]["done"] != true)
    {
        told.push(next(&mut socket));
        told.retain(|e| e["type"] == "plugins.changed");
    }
    assert_eq!(checks(&c, &cookie), json!([]));
    told.extend(sent(&c, &mut socket));
    told.retain(|e| e["type"] == "plugins.changed");
    let data: Vec<&Value> = told.iter().map(|e| &e["data"]).collect();
    assert_eq!(data, [&json!({ "done": false }), &json!({ "done": true })]);
    for marketplace in marketplaces(&c) {
        assert_eq!(marketplace["refreshed"], START + DAY + 1);
    }
}

#[test]
fn refused_checks_start_nothing() {
    let (c, cookie, git) = noted();
    add(&c, &cookie, &market(&c, &["jira"]).url());
    let cookie = later(&c, DAY + 1);
    let locked = sign_in(&c);
    let r = browser(&c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let runs = git.runs();
    let bearer = c.bearer();
    let token = ("Authorization", bearer.as_str());
    let send = |auth: &[(&str, &str)]| {
        let mut headers = auth.to_vec();
        headers.push(JSON);
        c.req("POST", CHECK, &headers, Some("{}"))
    };
    assert_error(&send(&[]), 401, "UNAUTHORIZED");
    assert_error(&send(&[token]), 403, "BROWSER_ONLY");
    assert_error(&send(&[("Cookie", &locked)]), 423, "LOCKED");
    for body in ["[]", "x", "1"] {
        let r = browser(&c, &cookie, "POST", CHECK, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    assert_eq!(checks(&c, &cookie), json!([]));
    assert_eq!(git.runs(), runs);

    assert_eq!(send(&[token, VIA]).status, 202);
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(git.downloads("qa"), 2);
}

#[test]
fn on_another_machine() {
    let (a, cookie, on_a) = noted();
    let (b, b_cookie, on_b) = noted();
    let repo = market(&b, &["jira"]);
    add(&a, &cookie, &repo.url());
    add(&b, &b_cookie, &repo.url());
    let (cookie, b_cookie) = (later(&a, DAY + 1), later(&b, DAY + 1));
    let bearer = a.bearer();
    let auth = [("Authorization", bearer.as_str())];
    let mut socket = try_connect(&a, "since=0&m=", &auth).unwrap();
    connect_to(&a, "m1", &b);
    while next(&mut socket)["type"] != "machine.resync" {}
    let runs = on_a.runs();

    let there = "/api/machines/m1/api/plugins/check";
    assert_error(
        &with_token(&a, "POST", there, Some("{}")),
        403,
        "BROWSER_ONLY",
    );
    assert_eq!(on_b.downloads("qa"), 1);
    let r = browser(&a, &cookie, "POST", there, Some("{}"));
    assert_eq!((r.status, r.body.as_str()), (202, ""));
    assert_eq!(when_checked(&b, &b_cookie), json!([]));
    assert_eq!(on_b.downloads("qa"), 2);
    assert_eq!(on_a.runs(), runs);
}

/// The marketplace `qa` with each of these plugins in a repository of its own, named after it,
/// and what is in each `source` besides the address.
fn far_market(c: &TestCore, plugins: &[(&str, Value)]) -> (Repo, Vec<Repo>) {
    let repos: Vec<Repo> = plugins
        .iter()
        .map(|(name, _)| Repo::new(c, name, &[("skills/a/SKILL.md", SKILL)]))
        .collect();
    (Repo::market(c, "qa", &far(&repos, plugins), &[]), repos)
}

fn far(repos: &[Repo], plugins: &[(&str, Value)]) -> Value {
    let plugin = |(repo, (name, more)): (&Repo, &(&str, Value))| {
        let mut source = json!({ "source": "url", "url": repo.url() });
        let fields = source.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        json!({ "name": name, "source": source })
    };
    let plugins: Vec<Value> = repos.iter().zip(plugins).map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

#[test]
fn checks_a_plugin_kept_elsewhere() {
    let (c, cookie, git) = noted();
    let (repo, far) = far_market(&c, &[("near", json!({})), ("away", json!({}))]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "near");
    assert_eq!(update(&c, &cookie, "near"), Value::Null);

    // Nothing new.
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!(git.downloads("near"), 2);
    assert_eq!(update(&c, &cookie, "near"), Value::Null);

    for repo in &far {
        repo.commit(&[(MANIFEST, &manifest("2.0.0")), (".mcp.json", MCP)]);
    }
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    let listed = list(&c, &cookie);
    let expected =
        json!({ "version": "2.0.0", "blocked": null, "extras": [], "addsMcpServers": 1 });
    assert_eq!(row(&listed, "near")["update"], expected);
    assert_eq!(row(&listed, "near")["updateError"], Value::Null);
    assert_eq!(row(&listed, "away")["install"], "unchecked");
    assert_eq!((git.downloads("near"), git.downloads("away")), (3, 0));
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());

    // One that cannot be installed, for a reason that is not packed.
    far[0].commit(&[("hooks/hooks.json", "{}")]);
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    let blocked = update(&c, &cookie, "near");
    assert_eq!(blocked["blocked"], "extras");
    assert_eq!(blocked["extras"], json!(["hooks"]));

    // One that cannot be packed.
    fs::remove_dir_all(far[0].dir.join("hooks")).unwrap();
    far[0].commit(&[
        (MANIFEST, r#"{"skills":"./more"}"#),
        ("more/a/SKILL.md", SKILL),
    ]);
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!(update(&c, &cookie, "near")["blocked"], "unreadable");
}

#[test]
fn a_refresh_during_a_check_goes_on_from_there() {
    let (c, cookie, git) = noted();
    let (repo, far) = far_market(&c, &[("far", json!({}))]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "far");
    far[0].commit(&[(MANIFEST, &manifest("2.0.0"))]);
    let cookie = later(&c, DAY + 1);
    git.hold_only("/repos/qa");
    check(&c, &cookie);
    wait_until("the download to start", || git.downloads("qa") == 2);
    git.let_new_ones_run();
    refreshed(&c, &cookie, &id);
    let now = marketplaces(&c);
    // The check still waits, and what the refresh left to do waits for it.
    let checking = json!([{ "marketplace": id, "checking": true, "error": null }]);
    assert_eq!(checks(&c, &cookie), checking);
    assert_eq!(git.downloads("far"), 1);
    fs::rename(&repo.dir, repo.dir.with_extension("away")).unwrap();
    git.go();
    // That it failed does not matter any more.
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(marketplaces(&c), now);
    assert_eq!(git.downloads("far"), 2);
    assert_eq!(update(&c, &cookie, "far"), newer(json!("2.0.0")));
}

#[test]
fn a_pinned_plugin() {
    let (c, cookie, git) = noted();
    let repo = Repo::new(&c, "far", &[("skills/a/SKILL.md", SKILL)]);
    let first = common::plugins::sh(&repo.dir, &["rev-parse", "HEAD"]);
    let second = repo.commit(&[("x.md", "x")]);
    let offer = |sha: &str, description: &str| {
        let source = json!({ "source": "url", "url": repo.url(), "sha": sha });
        let plugin = json!({ "name": "far", "source": source, "description": description });
        json!({ "name": "qa", "plugins": [plugin] })
    };
    let market = Repo::market(&c, "qa", &offer(&first, "One"), &[]);
    let id = add(&c, &cookie, &market.url());
    install(&c, &cookie, &id, "far");
    assert_eq!(git.downloads("far"), 1);

    // The same commit of the marketplace, another one, and by hand.
    for by_hand in [false, false, true] {
        let cookie = later(&c, DAY + 1);
        if by_hand {
            refreshed(&c, &cookie, &id);
            when_checked(&c, &cookie);
        } else {
            assert_eq!(check_all(&c, &cookie), json!([]));
        }
        let now = row(&list(&c, &cookie), "far");
        assert_eq!(now["install"], "yes");
        assert_eq!(now["update"], Value::Null);
        assert_eq!(git.downloads("far"), 1);
        market.commit(&[("README.md", "x")]);
    }

    market.offer(&offer(&first, "Two"));
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!(git.downloads("far"), 2);
    // The description is packed too.
    assert_eq!(update(&c, &cookie, "far"), newer(Value::Null));

    market.offer(&offer(&second, "Two"));
    let cookie = later(&c, DAY + 1);
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!(git.downloads("far"), 3);
    assert_eq!(update(&c, &cookie, "far"), newer(Value::Null));
}

#[test]
fn checks_what_was_never_checked() {
    let (c, cookie, git) = noted();
    let (repo, far) = far_market(&c, &[("far", json!({}))]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "far");
    far[0].commit(&[("x.md", "x")]);
    // Known already.
    assert_eq!(check_all(&c, &cookie), json!([]));
    assert_eq!((git.downloads("qa"), git.downloads("far")), (1, 1));

    let old = json!({ "extras": [], "version": null, "skills": 1, "mcp": {},
                      "claudeOnlyText": false });
    let old = old.to_string();
    let changes = [
        "DELETE FROM plugin_checks WHERE ?1 <> ''",
        "UPDATE plugin_checks SET result = ?1",
    ];
    for (at, change) in changes.into_iter().enumerate() {
        c.db().execute(change, [&old]).unwrap();
        assert_eq!(update(&c, &cookie, "far"), Value::Null);
        git.hold();
        check(&c, &cookie);
        let checking = json!([{ "marketplace": id, "checking": true, "error": null }]);
        assert_eq!(checks(&c, &cookie), checking);
        git.go();
        assert_eq!(when_checked(&c, &cookie), json!([]));
        assert_eq!((git.downloads("qa"), git.downloads("far")), (1, 2 + at));
        assert_eq!(update(&c, &cookie, "far"), newer(Value::Null));
    }
}

#[test]
fn a_plugin_elsewhere_that_cannot_be_checked() {
    let (c, cookie, git) = noted();
    let (repo, far) = far_market(&c, &[("far", json!({}))]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "far");
    let before = row(&list(&c, &cookie), "far");
    let away = far[0].dir.with_extension("away");
    fs::rename(&far[0].dir, &away).unwrap();
    let error = |cookie: &str| {
        // The marketplace itself is fine.
        assert_eq!(check_all(&c, cookie), json!([]));
        let now = row(&list(&c, cookie), "far");
        for field in ["installed", "version", "skills", "mcpServers", "agents"] {
            assert_eq!(now[field], before[field], "{field}");
        }
        now["updateError"].clone()
    };

    let cookie = later(&c, DAY + 1);
    let gone = error(&cookie);
    assert_ne!(gone.as_str().unwrap(), "");
    assert_eq!(git.downloads("far"), 2);
    assert_eq!(update(&c, &cookie, "far"), Value::Null);
    let cookie = later(&c, 3_599);
    assert_eq!(error(&cookie), gone);
    assert_eq!(git.downloads("far"), 2);

    fs::rename(&away, &far[0].dir).unwrap();
    far[0].commit(&[(MANIFEST, "{")]);
    let cookie = later(&c, 1);
    let broken = error(&cookie);
    let broken = broken.as_str().unwrap();
    assert!(broken.contains("plugin.json is not valid JSON"), "{broken}");
    assert_eq!(git.downloads("far"), 3);

    far[0].commit(&[(MANIFEST, &manifest("2.0.0"))]);
    let cookie = later(&c, 3_600);
    assert_eq!(error(&cookie), Value::Null);
    assert_eq!(update(&c, &cookie, "far"), newer(json!("2.0.0")));
    assert_eq!((git.downloads("qa"), git.downloads("far")), (2, 4));
}

#[test]
fn a_refresh_checks_the_rest() {
    let (c, cookie, git) = noted();
    let (repo, far) = far_market(&c, &[("far", json!({}))]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "far");
    let away = far[0].dir.with_extension("away");
    fs::rename(&far[0].dir, &away).unwrap();
    let cookie = later(&c, DAY + 1);
    check_all(&c, &cookie);
    let error = || row(&list(&c, &cookie), "far")["updateError"].clone();
    assert_ne!(error(), Value::Null);
    fs::rename(&away, &far[0].dir).unwrap();
    far[0].commit(&[(MANIFEST, &manifest("2.0.0"))]);

    git.hold_only("/repos/qa");
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(error(), Value::Null);
    git.go();
    assert_eq!(ended(&c, &cookie, &job), None);
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(update(&c, &cookie, "far"), newer(json!("2.0.0")));

    // The job does not wait for it.
    far[0].commit(&[(MANIFEST, &manifest("3.0.0"))]);
    git.hold_only("/repos/far");
    refreshed(&c, &cookie, &id);
    let checking = json!([{ "marketplace": id, "checking": true, "error": null }]);
    assert_eq!(checks(&c, &cookie), checking);
    assert!(jobs(&c, &cookie).is_empty());
    git.go();
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(update(&c, &cookie, "far"), newer(json!("3.0.0")));
}
