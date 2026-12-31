#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::live::{calls, live, script_path, send, wait_until, write_script};
use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, agent, assert_error, core_with_agents_and,
    default_dir, ended, found, install as put_in_store, names_in, plugins_dir, started, store,
};
use common::{Resp, TestCore, files_under};
use hub_agent::plugins::Found;
use hub_platform::dir_key;
use hub_platform::testing::{write_failing_cli, write_fake_cli};
use serde_json::{Value, json};

fn add_market(c: &TestCore, cookie: &str, plugins: &[&str]) -> String {
    let offered: Vec<Value> = plugins
        .iter()
        .map(|name| json!({ "name": name, "source": format!("./{name}") }))
        .collect();
    let files: Vec<(String, &str)> = plugins
        .iter()
        .map(|name| (format!("{name}/skills/a/SKILL.md"), SKILL))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let market = json!({ "name": "qa", "plugins": offered });
    add(c, cookie, &Repo::market(c, "qa", &market, &files).url())
}

fn install(c: &TestCore, cookie: &str, market: &str, plugin: &str) -> Resp {
    let body = json!({ "marketplace": market, "plugin": plugin }).to_string();
    browser(c, cookie, "POST", INSTALLED, Some(&body))
}

fn install_ok(c: &TestCore, cookie: &str, market: &str, plugin: &str) {
    let id = started(&install(c, cookie, market, plugin));
    assert_eq!(ended(c, cookie, &id), None);
}

fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Option<Value> {
    let r = browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None);
    ended(c, cookie, &started(&r))
}

fn put_row(c: &TestCore, kind: &str, project: &str, plugin: &str, on: bool) {
    c.db()
        .execute(
            "INSERT INTO project_switches (kind, project_key, plugin, is_on)
             VALUES (?1, ?2, ?3, ?4)",
            (kind, project, plugin, on),
        )
        .unwrap();
}

fn rows(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut rows = db
        .prepare(
            "SELECT project_key || ' ' || plugin || ' ' || is_on FROM project_switches ORDER BY 1",
        )
        .unwrap();
    let rows = rows.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn folder(c: &TestCore, rel: &str) -> PathBuf {
    plugins_dir(c, "projects").join(rel)
}

fn plugin_on(c: &TestCore, name: &str) -> PathBuf {
    folder(c, "on")
        .join(name)
        .join(".agents/plugins")
        .join(name)
}

fn off_file(c: &TestCore, name: &str) -> PathBuf {
    folder(c, "off").join(name).join(".agents/plugins.json")
}

fn contents(dir: &Path, except: &[&str]) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = files_under(dir)
        .into_iter()
        .map(|file| {
            (
                file.strip_prefix(dir).unwrap().to_path_buf(),
                fs::read(&file).unwrap(),
            )
        })
        .filter(|(rel, _)| !except.contains(&rel.to_str().unwrap()))
        .collect();
    files.sort();
    files
}

fn assert_ready(c: &TestCore, name: &str) {
    let packed = contents(&store(c).join("plugins").join(name), &[]);
    assert!(!packed.is_empty());
    assert_eq!(contents(&plugin_on(c, name), &["plugin.json"]), packed);
    assert!(plugin_on(c, name).join("plugin.json").is_file());
    assert_eq!(files_under(&folder(c, "off").join(name)).len(), 1);
    let off: Value = serde_json::from_slice(&fs::read(off_file(c, name)).unwrap()).unwrap();
    assert_eq!(off, json!({ "exclude": [name] }));
}

fn log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap()
}

fn core_without_plugins(
    kinds: &[&str],
    with_folders: &[&str],
) -> (TestCore, String, FakePlugins, Vec<String>) {
    let (c, cookie, fake, ids) = core_with_agents_and(kinds, |c| {
        c.session_script = Some(script_path(c));
    });
    with_folders.iter().for_each(|kind| fake.use_folders(kind));
    for kind in kinds {
        sign_in_to(&default_dir(&c, kind));
    }
    (c, cookie, fake, ids)
}

fn core_with_sessions(
    kinds: &[&str],
    with_folders: &[&str],
) -> (TestCore, String, FakePlugins, Vec<String>) {
    let (c, cookie, fake, ids) = core_without_plugins(kinds, with_folders);
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    install_ok(&c, &cookie, &market, "jira");
    install_ok(&c, &cookie, &market, "jenkins");
    (c, cookie, fake, ids)
}

fn sign_in_to(dir: &Path) {
    let token = "antigravity-cli/antigravity-oauth-token";
    for file in [".credentials.json", "auth.json", token] {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), "").unwrap();
    }
}

fn start(c: &TestCore, agent: &str, cwd: &Path) -> Resp {
    let id = format!("aaaaaaaa-0000-4000-8000-{:012}", calls(c).len() + 1);
    write_script(c, live(json!({ "agentSessionId": id }), json!({})));
    let body = json!({ "agentId": agent, "cwd": cwd, "text": "" }).to_string();
    send(c, "POST", "/api/sessions", Some(&body))
}

fn start_ok(c: &TestCore, agent: &str, cwd: &Path) -> String {
    let r = start(c, agent, cwd);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn is_ended(c: &TestCore, id: &str) -> bool {
    let sessions = common::live::list(c);
    let session = sessions.iter().find(|session| session["id"] == id);
    session.unwrap()["state"] == "ended"
}

fn end(c: &TestCore, id: &str) {
    let r = send(c, "POST", &format!("/api/sessions/{id}/end"), Some("{}"));
    assert!(r.status < 300, "{}", r.body);
    wait_until("the session to end", || is_ended(c, id));
}

fn resume(c: &TestCore, id: &str) -> Resp {
    let sessions = common::live::list(c);
    let session = sessions.iter().find(|session| session["id"] == id);
    let id_there = session.unwrap()["agentSessionId"].as_str().unwrap();
    let mut script = live(json!({}), json!({}));
    script["history"][id_there] = json!({ "items": [], "title": "x", "updatedAt": null });
    write_script(c, script);
    send(c, "POST", &format!("/api/sessions/{id}/resume"), Some("{}"))
}

fn resume_ok(c: &TestCore, id: &str) {
    let r = resume(c, id);
    assert_eq!(r.status, 200, "{}", r.body);
}

fn starts(c: &TestCore) -> Vec<Value> {
    let mut calls = calls(c);
    calls.retain(|call| call["call"] == "start");
    calls
}

fn given(c: &TestCore) -> Value {
    starts(c).last().unwrap()["plugins"].clone()
}

fn new_dir(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.dir.path().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

const CANT_APPLY: &str = "Couldn't apply this project's plugins: ";

fn assert_not_started(r: &Resp) {
    assert_error(r, 424, "AGENT_START_FAILED");
    let message = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(message.starts_with(CANT_APPLY), "{message}");
    assert_eq!(message.matches(CANT_APPLY).count(), 1, "{message}");
}

#[test]
fn starts_with_the_projects_plugins() {
    let (c, _, _, ids) = core_with_sessions(&["claude"], &[]);
    let work = new_dir(&c, "work");
    let id = start_ok(&c, &ids[0], &work);
    assert!(starts(&c)[0].get("plugins").is_none());
    end(&c, &id);
    resume_ok(&c, &id);
    assert!(starts(&c)[1].get("plugins").is_none());
    end(&c, &id);

    let key = dir_key(&work);
    put_row(&c, "claude", &key, "jira", false);
    let hub_id = hub_core::store::hub_id(&c.db()).unwrap().unwrap();
    let market = format!("alweice-hub-{}", hub_id[hub_id.len() - 6..].to_lowercase());
    let expected = |switches: Value| {
        json!({
            "market": market, "hub": hub_id, "folders": plugins_dir(&c, "projects"),
            "switches": switches,
        })
    };
    start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c), expected(json!({ "jira": false })));
    put_row(&c, "claude", &key, "jenkins", true);
    let both = expected(json!({ "jira": false, "jenkins": true }));
    resume_ok(&c, &id);
    assert_eq!(
        starts(&c).last().unwrap()["resume"],
        starts(&c)[1]["resume"]
    );
    assert_eq!(given(&c), both);

    fs::remove_dir_all(store(&c).join("plugins")).unwrap();
    start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c), both);
}

#[test]
fn one_that_is_being_removed_is_off() {
    let (c, cookie, fake, ids) = core_with_sessions(&["claude", "agy"], &["agy"]);
    let work = new_dir(&c, "work");
    let key = dir_key(&work);
    for kind in ["claude", "agy"] {
        put_row(&c, kind, &key, "Jira", true);
        put_row(&c, kind, &key, "jenkins", true);
    }
    let running = start_ok(&c, &ids[0], &work);
    let restart = |id: &str| view(&c, &cookie, id)["restart"].clone();
    assert_eq!(restart(&running), false);
    fake.fail("claude", "remove", "claude said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_eq!(restart(&running), true);
    fs::remove_dir_all(folder(&c, "off/jira")).unwrap();
    for id in &ids {
        let id = start_ok(&c, id, &work);
        assert_eq!(restart(&id), false);
        let shown = pairs(&[("jenkins", json!(true)), ("jira", json!(false))]);
        assert_eq!(each(&view(&c, &cookie, &id), "set"), shown);
        let switches = json!({ "Jira": false, "jenkins": true });
        assert_eq!(given(&c)["switches"], switches);
    }
    assert!(off_file(&c, "Jira").is_file());
    assert_eq!(rows(&c).len(), 4);
}

#[test]
fn one_that_is_being_removed_cannot_be_set() {
    let (c, cookie, fake, ids) = core_with_sessions(&["claude", "agy"], &["agy"]);
    fake.fail("claude", "remove", "claude said no");
    let work = new_dir(&c, "work");
    let sessions = [&ids[0], &ids[1]].map(|id| start_ok(&c, id, &work));
    put_ok(&c, &cookie, &sessions[0], "jira", json!(true));
    assert!(uninstall(&c, &cookie, "jira").is_some());
    let _ = fs::remove_dir_all(folder(&c, "off/jira"));
    let before = rows(&c);
    for id in &sessions {
        for on in [json!(true), json!(false), Value::Null] {
            let r = put(&c, &cookie, id, "JIRA", on);
            assert_error(&r, 409, "PLUGIN_REMOVING");
        }
        put_ok(&c, &cookie, id, "jenkins", json!(true));
        put_ok(&c, &cookie, id, "jenkins", Value::Null);
    }
    assert_eq!(rows(&c), before);
    assert!(!folder(&c, "off/jira").exists());
}

#[test]
fn what_stops_a_start() {
    let (mut c, _, _, ids) = core_with_sessions(&["claude"], &[]);
    let work = new_dir(&c, "work");
    put_row(&c, "claude", &dir_key(&work), "jira", false);
    let id = start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": false }));
    end(&c, &id);
    wait_until("the folder to be known", || {
        common::live::list(&c)[0]["folder"]["kind"] == "plain"
    });

    let (_, why) = break_git(&mut c);
    let unknown = new_dir(&c, "unknown");
    put_row(&c, "claude", &dir_key(&unknown), "jira", false);
    start_ok(&c, &ids[0], &unknown);
    assert_eq!(given(&c), Value::Null);
    assert!(log(&c).contains(why), "{}", log(&c));
    start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": false }));

    c.db()
        .execute("ALTER TABLE project_switches RENAME TO away", [])
        .unwrap();
    let (before, listed) = (calls(&c), common::live::list(&c).len());
    assert_not_started(&start(&c, &ids[0], &work));
    assert_not_started(&resume(&c, &id));
    assert!(is_ended(&c, &id));
    assert_eq!(common::live::list(&c).len(), listed);
    assert_eq!(calls(&c), before);
}

#[test]
fn the_off_folder_is_checked_before_a_start() {
    let (c, _, _, ids) = core_with_sessions(&["agy", "claude"], &["agy"]);
    let work = new_dir(&c, "work");
    for kind in ["agy", "claude"] {
        put_row(&c, kind, &dir_key(&work), "jira", false);
    }
    let file = off_file(&c, "jira");
    let id = start_ok(&c, &ids[0], &work);
    end(&c, &id);

    fs::remove_dir_all(folder(&c, "off/jira")).unwrap();
    start_ok(&c, &ids[0], &work);
    assert_ready(&c, "jira");
    fs::write(&file, r#"{"exclude":["jirb"]}"#).unwrap();
    resume_ok(&c, &id);
    assert_ready(&c, "jira");
    end(&c, &id);
    fs::remove_file(&file).unwrap();
    fs::create_dir_all(file.join("x")).unwrap();
    start_ok(&c, &ids[0], &work);
    assert_ready(&c, "jira");

    fs::remove_dir_all(folder(&c, "off")).unwrap();
    fs::write(folder(&c, "off"), "x").unwrap();
    let before = calls(&c);
    assert_not_started(&start(&c, &ids[0], &work));
    assert_not_started(&resume(&c, &id));
    assert!(is_ended(&c, &id));
    assert_eq!(calls(&c), before);
    start_ok(&c, &ids[1], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": false }));
    c.db()
        .execute("UPDATE project_switches SET is_on = 1", [])
        .unwrap();
    start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": true }));
}

fn session_path(id: &str) -> String {
    format!("/api/plugins/sessions/{id}")
}

fn view(c: &TestCore, cookie: &str, id: &str) -> Value {
    let r = browser(c, cookie, "GET", &session_path(id), None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn put(c: &TestCore, cookie: &str, id: &str, plugin: &str, on: Value) -> Resp {
    let path = format!("{}/{plugin}", session_path(id));
    let body = json!({ "on": on }).to_string();
    browser(c, cookie, "PUT", &path, Some(&body))
}

fn put_ok(c: &TestCore, cookie: &str, id: &str, plugin: &str, on: Value) -> bool {
    let r = put(c, cookie, id, plugin, on.clone());
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    let restart = body["restart"].as_bool().unwrap();
    assert_eq!(body, json!({ "set": on, "restart": restart }));
    restart
}

fn each(view: &Value, field: &str) -> Vec<(String, Value)> {
    let plugins = view["plugins"].as_array().unwrap().iter();
    plugins
        .map(|plugin| {
            let name = plugin["name"].as_str().unwrap().to_string();
            (name, plugin[field].clone())
        })
        .collect()
}

fn pairs(all: &[(&str, Value)]) -> Vec<(String, Value)> {
    all.iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect()
}

fn break_git(c: &mut TestCore) -> (String, &'static str) {
    let why = "fatal: detected dubious ownership of abcdefghijklmnopqrstuvwxyz0123456789";
    let bin = new_dir(c, "failing-git");
    c.git = Some(write_failing_cli(&bin, "git", why, 128).unwrap());
    c.restart();
    let shown = "fatal: detected dubious ownership of [redacted]";
    (common::sign_in(c), shown)
}

#[test]
fn why_a_plugin_is_blocked() {
    let (c, cookie, fake, ids) = core_without_plugins(&["claude", "agy"], &["agy"]);
    let skill = ("skills/a/SKILL.md", SKILL);
    let odd = (".mcp.json", r#"{"mcpServers":{"odd":{"command":"x"}}}"#);
    let names = [
        "absent", "both", "broken", "excluded", "fine", "other", "server",
    ];
    for name in names {
        let files = [skill, odd];
        let count = if name == "server" { 2 } else { 1 };
        put_in_store(&c, "01M", name, &files[..count]);
    }
    let broken = |name: &str| Found {
        error: Some("bad".to_string()),
        ..found(name, true, true)
    };
    for kind in ["claude", "agy"] {
        fake.cannot_use(kind, "odd");
        fake.exclude(kind, &["BOTH", "excluded", "other", "server", "off"]);
        fake.put(kind, broken("both"));
        fake.put(kind, broken("broken"));
        fake.put(kind, found("excluded", true, true));
        fake.put(kind, found("fine", true, true));
        fake.put(kind, found("other", false, true));
    }
    let work = new_dir(&c, "work");
    let id = start_ok(&c, &ids[0], &work);
    let shown = view(&c, &cookie, &id);
    assert_eq!(
        each(&shown, "blocked"),
        pairs(&[
            ("absent", json!("not_installed")),
            ("both", json!("excluded")),
            ("broken", json!("unreadable")),
            ("excluded", json!("excluded")),
            ("fine", Value::Null),
            ("other", json!("outside")),
            ("server", json!("cant_use")),
        ])
    );
    assert_eq!(
        each(&shown, "default"),
        pairs(&[
            ("absent", json!("off")),
            ("both", json!("on")),
            ("broken", json!("on")),
            ("excluded", json!("on")),
            ("fine", json!("on")),
            ("other", Value::Null),
            ("server", json!("off")),
        ])
    );

    fake.put("claude", found("server", true, true));
    let shown = view(&c, &cookie, &id);
    let of_server = |field: &str| each(&shown, field)[6].clone();
    assert_eq!(of_server("blocked"), ("server".into(), json!("cant_use")));
    assert_eq!(of_server("default"), ("server".into(), json!("off")));

    put_in_store(&c, "01M", "off", &[skill]);
    fake.put("agy", found("off", true, false));
    let with_folders = start_ok(&c, &ids[1], &work);
    let mut expected = pairs(&[
        ("absent", Value::Null),
        ("both", json!("excluded")),
        ("broken", json!("unreadable")),
        ("excluded", json!("excluded")),
        ("fine", Value::Null),
        ("off", json!("off_in_agent")),
        ("other", json!("outside")),
        ("server", json!("cant_use")),
    ]);
    let shown = view(&c, &cookie, &with_folders);
    assert_eq!(each(&shown, "blocked"), expected);
    assert_eq!(names_in(&folder(&c, "on")).len(), 8);
    assert_eq!(names_in(&folder(&c, "")), ["on"]);
    fs::remove_dir_all(folder(&c, "on/absent")).unwrap();
    fs::remove_file(plugin_on(&c, "fine").join("plugin.json")).unwrap();
    fake.fail("agy", "convert", "agy cannot have it");
    let shown = view(&c, &cookie, &with_folders);
    expected[0].1 = json!("unreadable");
    expected[4].1 = json!("unreadable");
    assert_eq!(each(&shown, "blocked"), expected);
    fake.mend("agy", "convert");
    let shown = view(&c, &cookie, &with_folders);
    assert_eq!(each(&shown, "blocked")[0].1, Value::Null);

    fake.fail("claude", "list", "cannot read it");
    let shown = view(&c, &cookie, &id);
    assert_eq!(shown["agent"]["error"], "cannot read it");
    for (name, blocked) in each(&shown, "blocked") {
        assert_eq!(blocked, "unknown", "{name}");
    }
    fs::remove_dir_all(c.bin()).unwrap();
    let shown = view(&c, &cookie, &id);
    assert_eq!(shown["agent"]["available"], false);
    assert!(shown["agent"]["reason"].is_string());
    for (name, blocked) in each(&shown, "blocked") {
        assert_eq!(blocked, "unavailable", "{name}");
    }
    for (name, default) in each(&shown, "default") {
        assert_eq!(default, Value::Null, "{name}");
    }
}

#[test]
fn a_new_agent_has_what_is_installed() {
    let (c, cookie, _, _) = core_with_sessions(&["claude"], &[]);
    write_fake_cli(&c.bin(), "codex", "1.0.0").unwrap();
    sign_in_to(&default_dir(&c, "codex"));
    let new = agent(&c, "codex", "B", None);
    let id = start_ok(&c, &new, &new_dir(&c, "work"));
    let is_free = |shown: &Value| {
        let blocked = each(shown, "blocked");
        blocked == pairs(&[("jenkins", Value::Null), ("jira", Value::Null)])
    };
    wait_until("both", || is_free(&view(&c, &cookie, &id)));
}

#[test]
fn the_default_is_what_is_set_for_the_agent() {
    let (c, cookie, fake, ids) = core_with_sessions(&["claude"], &[]);
    let id = start_ok(&c, &ids[0], &new_dir(&c, "work"));
    let default = || each(&view(&c, &cookie, &id), "default")[1].1.clone();
    let run = |sql: &str| c.db().execute_batch(sql).unwrap();
    assert_eq!(default(), "on");
    run("UPDATE plugin_settings SET is_on = 0");
    assert_eq!(default(), "off");
    run(
        "INSERT INTO plugin_pending (agent_id, plugin, is_on, had_ours)
         SELECT id, 'JIRA', 1, 1 FROM agents",
    );
    assert_eq!(default(), "on");
    run("DELETE FROM plugin_pending; DELETE FROM plugin_settings");
    assert_eq!(default(), "on");
    run("INSERT INTO plugin_settings (agent_id, plugin, is_on) SELECT id, 'jira', 1 FROM agents");
    fake.take("claude", "jira");
    assert_eq!(default(), "off");
}

#[test]
fn says_when_a_restart_is_needed() {
    let (c, cookie, _, ids) = core_with_sessions(&["claude"], &[]);
    let id = start_ok(&c, &ids[0], &new_dir(&c, "work"));
    let shown = || view(&c, &cookie, &id)["restart"].clone();
    assert_eq!(shown(), false);
    assert!(put_ok(&c, &cookie, &id, "jira", json!(true)));
    assert_eq!(shown(), true);
    assert!(!put_ok(&c, &cookie, &id, "jira", Value::Null));
    assert_eq!(shown(), false);

    assert!(put_ok(&c, &cookie, &id, "jira", json!(false)));
    end(&c, &id);
    assert_eq!(shown(), false);
    assert!(!put_ok(&c, &cookie, &id, "jenkins", json!(true)));
    resume_ok(&c, &id);
    assert_eq!(shown(), false);
    let switches = json!({ "jira": false, "jenkins": true });
    assert_eq!(given(&c)["switches"], switches);
    assert!(put_ok(&c, &cookie, &id, "jira", json!(true)));
    assert!(!put_ok(&c, &cookie, &id, "jira", json!(false)));
}

fn make_old(c: &TestCore, name: &str) {
    let marker = plugin_on(c, name).join(".alweice-hub.json");
    let text = fs::read_to_string(&marker).unwrap();
    assert!(text.contains("2027-01-15"));
    fs::write(&marker, text.replace("2027-01-15", "2026-01-15")).unwrap();
    fs::write(plugin_on(c, name).join("skills/a/SKILL.md"), "old").unwrap();
}

#[test]
fn an_old_folder_is_made_again() {
    let (c, cookie, fake, ids) = core_with_sessions(&["agy"], &["agy"]);
    let id = start_ok(&c, &ids[0], &new_dir(&c, "work"));
    let made = fake.converted().len();
    make_old(&c, "jira");
    view(&c, &cookie, &id);
    assert_ready(&c, "jira");
    make_old(&c, "jira");
    put_ok(&c, &cookie, &id, "jira", json!(true));
    assert_ready(&c, "jira");
    view(&c, &cookie, &id);
    put_ok(&c, &cookie, &id, "jira", json!(true));
    assert_eq!(fake.converted().len(), made + 2);

    make_old(&c, "jira");
    fake.fail("agy", "convert", "agy cannot have it");
    let blocked = each(&view(&c, &cookie, &id), "blocked");
    assert_eq!(blocked[1], ("jira".to_string(), Value::Null));
    put_ok(&c, &cookie, &id, "jira", json!(true));
}

/// Only Windows keeps a folder where it is while a file in it is open.
#[cfg(windows)]
#[test]
fn a_folder_in_use_is_replaced_later() {
    let (c, cookie, _, ids) = core_with_sessions(&["agy"], &["agy"]);
    let work = new_dir(&c, "work");
    let id = start_ok(&c, &ids[0], &work);
    make_old(&c, "jira");
    let skill = plugin_on(&c, "jira").join("skills/a/SKILL.md");
    let open = fs::File::open(&skill).unwrap();
    let blocked = each(&view(&c, &cookie, &id), "blocked");
    assert_eq!(blocked[1], ("jira".to_string(), Value::Null));
    put_ok(&c, &cookie, &id, "jira", json!(true));
    assert_eq!(rows(&c), [format!("{} jira 1", dir_key(&work))]);
    assert_eq!(fs::read_to_string(&skill).unwrap(), "old");
    assert!(log(&c).contains("cannot make the folder of jira"));
    drop(open);
    view(&c, &cookie, &id);
    assert_ready(&c, "jira");
}
