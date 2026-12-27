//! The plugins of one project in one agent (PRD-54): keeping them, the folders some agents are
//! given, and starting agents with them. The agents' plugins are in memory
//! (`common::plugins`) and their sessions run on the script driver; no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::live::{calls, live, script_path, send, wait_until, write_script};
use common::machines::{browser, connect_to, with_token};
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, agent, assert_error, core_with_agents,
    core_with_agents_and, default_dir, ended, events, found, install as put_in_store, jobs,
    names_in, plugins_dir, sent, sh, started, store,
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

/// Everything set, as `project plugin on`.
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

/// A core with an agent of each of `kinds`, and `jira` and `jenkins` installed in them.
fn core_with_plugins(kinds: &[&str]) -> (TestCore, String, FakePlugins, Vec<String>, String) {
    let (c, cookie, fake, ids) = core_with_agents(kinds);
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    install_ok(&c, &cookie, &market, "jira");
    install_ok(&c, &cookie, &market, "jenkins");
    (c, cookie, fake, ids, market)
}

#[test]
fn removing_a_plugin_forgets_its_settings() {
    let (c, cookie, fake, _, _) = core_with_plugins(&["claude", "codex"]);
    put_row(&c, "claude", "one", "jira", true);
    put_row(&c, "codex", "two", "JIRA", false);
    put_row(&c, "codex", "two", "jenkins", false);
    let before = rows(&c);

    fake.fail("codex", "remove", "codex said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_eq!(rows(&c), before);

    fake.mend("codex", "remove");
    assert_eq!(uninstall(&c, &cookie, "jira"), None);
    assert_eq!(rows(&c), ["two jenkins 0"]);
}

#[test]
fn installing_starts_without_settings() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    put_row(&c, "claude", "one", "Jira", false);
    put_row(&c, "claude", "two", "jira", true);
    put_row(&c, "claude", "two", "jenkins", true);
    install_ok(&c, &cookie, &market, "jira");
    assert_eq!(rows(&c), ["two jenkins 1"]);

    // They cannot be forgotten: nothing is installed.
    c.db()
        .execute("ALTER TABLE project_switches RENAME TO away", [])
        .unwrap();
    let id = started(&install(&c, &cookie, &market, "jenkins"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "INTERNAL");
    assert_eq!(names_in(&store(&c).join("plugins")), ["jira"]);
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

/// As [`core_with_plugins`], for one agent whose kind is given folders.
fn core_with_folders() -> (TestCore, String, FakePlugins, String, String) {
    let (c, cookie, fake, ids) = core_with_agents(&["agy"]);
    fake.use_folders("agy");
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    install_ok(&c, &cookie, &market, "jira");
    install_ok(&c, &cookie, &market, "jenkins");
    (c, cookie, fake, ids[0].clone(), market)
}

#[test]
fn folders_are_ready_after_an_install() {
    let (c, _, fake, _, _) = core_with_folders();
    for name in ["jira", "jenkins"] {
        assert_ready(&c, name);
    }
    assert_eq!(
        fake.converted(),
        ["jira", "jenkins"].map(|name| plugin_on(&c, name))
    );
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);

    // Nobody needs them.
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    fake.use_folders("agy");
    let market = add_market(&c, &cookie, &["jira"]);
    install_ok(&c, &cookie, &market, "jira");
    assert!(names_in(&folder(&c, "")).is_empty());
    assert!(fake.converted().is_empty());
}

#[test]
fn an_install_outlives_a_failed_conversion() {
    let (c, cookie, fake, _) = core_with_agents(&["agy"]);
    fake.use_folders("agy");
    fake.fail("agy", "convert", "agy cannot have it");
    let market = add_market(&c, &cookie, &["jira"]);
    install_ok(&c, &cookie, &market, "jira");
    assert_eq!(names_in(&store(&c).join("plugins")), ["jira"]);
    assert!(names_in(&folder(&c, "on")).is_empty());
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);
    assert_eq!(names_in(&folder(&c, "off")), ["jira"]);
    assert!(log(&c).contains("agy cannot have it"), "{}", log(&c));
}

#[test]
fn a_restart_puts_the_folders_right() {
    let (mut c, _, fake, _, _) = core_with_folders();
    // Untouched, nothing is made again.
    c.restart();
    assert_eq!(fake.converted().len(), 2);

    let gone = [folder(&c, "on/jira"), folder(&c, "off/jira")];
    for gone in gone {
        fs::remove_dir_all(gone).unwrap();
    }
    for more in ["on/old/x", "off/old/x", ".tmp-1/x"] {
        fs::create_dir_all(folder(&c, more)).unwrap();
    }
    let marker = plugin_on(&c, "jenkins").join(".alweice-hub.json");
    let text = fs::read_to_string(&marker).unwrap();
    assert!(text.contains("2027-01-15"));
    fs::write(&marker, text.replace("2027-01-15", "2026-01-15")).unwrap();
    fs::write(plugin_on(&c, "jenkins").join("skills/a/SKILL.md"), "old").unwrap();
    c.restart();
    for name in ["jira", "jenkins"] {
        assert_ready(&c, name);
    }
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);
    for kind in ["on", "off"] {
        assert_eq!(names_in(&folder(&c, kind)), ["jenkins", "jira"]);
    }
    assert_eq!(fake.converted().len(), 4);
}

#[test]
fn folders_go_with_the_plugin() {
    let (c, cookie, fake, _, _) = core_with_folders();
    fake.fail("agy", "remove", "agy said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_ready(&c, "jira");

    fake.mend("agy", "remove");
    assert_eq!(uninstall(&c, &cookie, "jira"), None);
    for kind in ["on", "off"] {
        assert_eq!(names_in(&folder(&c, kind)), ["jenkins"]);
    }
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);
}

/// A core whose sessions run on the script driver, with an agent of each of `kinds` signed in;
/// the kinds in `with_folders` are given folders.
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

/// [`core_without_plugins`] with `jira` and `jenkins` installed in every agent.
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

/// Has every kind of agent look signed in with the folder `dir`.
fn sign_in_to(dir: &Path) {
    let token = "antigravity-cli/antigravity-oauth-token";
    for file in [".credentials.json", "auth.json", token] {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), "").unwrap();
    }
}

fn start(c: &TestCore, agent: &str, cwd: &Path) -> Resp {
    // An agent's sessions have different ids.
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
    // The script only goes on with a session it has.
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

fn new_repo(c: &TestCore, name: &str) -> PathBuf {
    Repo::new(c, name, &[("a.txt", "a")]).dir
}

/// The key of the project of the repo at `dir`, as git spells it.
fn repo_key(dir: &Path) -> String {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    dir_key(&hub_platform::normalize_dir(&sh(dir, &args), Path::new("/")).unwrap())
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

    // What the store holds does not matter.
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
    // It would be off in a new one.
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
    // The folder that turns it off is there for the agent that needs one.
    assert!(off_file(&c, "Jira").is_file());
    // What is set stays.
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
fn only_this_project_and_kind() {
    let (c, _, _, ids) = core_with_sessions(&["claude", "codex"], &[]);
    let other_dir = new_dir(&c, "home/.claude-other");
    sign_in_to(&other_dir);
    let same_kind = agent(&c, "claude", "C", Some(&other_dir));
    let (repo, other) = (new_repo(&c, "one"), new_repo(&c, "two"));
    let linked = c.dir.path().join("linked");
    sh(
        &repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "x"],
    );
    let deep = linked.join("deep");
    fs::create_dir(&deep).unwrap();
    put_row(&c, "claude", &repo_key(&repo), "jira", false);
    for (agent, cwd, is_given) in [
        (&ids[0], &repo, true),
        (&ids[0], &linked, true),
        (&ids[0], &deep, true),
        (&ids[0], &other, false),
        (&ids[1], &repo, false),
        (&same_kind, &repo, true),
    ] {
        start_ok(&c, agent, cwd);
        let expected = match is_given {
            true => json!({ "jira": false }),
            false => Value::Null,
        };
        assert_eq!(given(&c)["switches"], expected, "{agent} {}", cwd.display());
    }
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

    // Nobody can tell which project it is: as if nothing were set.
    let (_, why) = break_git(&mut c);
    let unknown = new_dir(&c, "unknown");
    put_row(&c, "claude", &dir_key(&unknown), "jira", false);
    start_ok(&c, &ids[0], &unknown);
    assert_eq!(given(&c), Value::Null);
    assert!(log(&c).contains(why), "{}", log(&c));
    // Known from before.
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
    // As long as it was.
    fs::write(&file, r#"{"exclude":["jirb"]}"#).unwrap();
    resume_ok(&c, &id);
    assert_ready(&c, "jira");
    end(&c, &id);
    fs::remove_file(&file).unwrap();
    fs::create_dir_all(file.join("x")).unwrap();
    start_ok(&c, &ids[0], &work);
    assert_ready(&c, "jira");

    // It cannot be written.
    fs::remove_dir_all(folder(&c, "off")).unwrap();
    fs::write(folder(&c, "off"), "x").unwrap();
    let before = calls(&c);
    assert_not_started(&start(&c, &ids[0], &work));
    assert_not_started(&resume(&c, &id));
    assert!(is_ended(&c, &id));
    assert_eq!(calls(&c), before);
    // Only an agent that is given folders needs it, and only for what is off.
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

/// Waits until the core lists the project at `root`: its pages are told of that too.
fn wait_until_listed(c: &TestCore, cookie: &str, root: &Path) {
    wait_until("the project to be listed", || {
        let shown = browser(c, cookie, "GET", "/api/plugins/hub", None).json();
        let projects = shown["projects"].as_array().unwrap();
        projects
            .iter()
            .any(|project| project["root"] == json!(root))
    });
}

/// Sets it, which works; whether the session has to start again.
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

/// Has git fail from now on, and the core start again; the cookie then, and why git fails, as it is shown.
fn break_git(c: &mut TestCore) -> (String, &'static str) {
    let why = "fatal: detected dubious ownership of abcdefghijklmnopqrstuvwxyz0123456789";
    let bin = new_dir(c, "failing-git");
    c.git = Some(write_failing_cli(&bin, "git", why, 128).unwrap());
    c.restart();
    let shown = "fatal: detected dubious ownership of [redacted]";
    (common::sign_in(c), shown)
}

#[test]
fn the_whole_answer() {
    let (c, cookie, fake, ids) = core_without_plugins(&["claude"], &[]);
    let repo = new_repo(&c, "one");
    let web = repo.join("web");
    fs::create_dir(&web).unwrap();
    let id = start_ok(&c, &ids[0], &web);
    let project = json!({ "name": "one", "root": repo });
    let agent = json!({
        "id": ids[0], "name": "A", "available": true, "reason": null, "error": null,
    });
    assert_eq!(
        view(&c, &cookie, &id),
        json!({
            "project": project, "projectError": null, "agent": agent, "plugins": [],
            "restart": false,
        })
    );

    let manifest = r#"{"name":"Zed","version":"1.13.0","description":"Does it."}"#;
    let mcp = r#"{"mcpServers":{"one":{"command":"x"}}}"#;
    let files = [
        ("skills/a/SKILL.md", SKILL),
        ("skills/b/SKILL.md", SKILL),
        (".claude-plugin/plugin.json", manifest),
        (".mcp.json", mcp),
    ];
    put_in_store(&c, "01M", "Zed", &files);
    put_in_store(&c, "01M", "jira", &files[..1]);
    fake.put("claude", found("Zed", true, true));
    fake.put("claude", found("jira", true, false));
    put_row(&c, "claude", &repo_key(&repo), "zed", false);
    let expected = |restart: bool| {
        json!({
            "project": project,
            "projectError": null,
            "agent": agent,
            "plugins": [
                {
                    "name": "jira", "description": null, "version": null, "skills": 1,
                    "mcpServers": 0, "claudeOnlyText": false, "default": "off", "set": null,
                    "blocked": null,
                },
                {
                    "name": "Zed", "description": "Does it.", "version": "1.13.0", "skills": 2,
                    "mcpServers": 1, "claudeOnlyText": false, "default": "on", "set": false,
                    "blocked": null,
                },
            ],
            "restart": restart,
        })
    };
    assert_eq!(view(&c, &cookie, &id), expected(true));
    end(&c, &id);
    assert_eq!(view(&c, &cookie, &id), expected(false));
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

    // Also when it is installed there, and on.
    fake.put("claude", found("server", true, true));
    let shown = view(&c, &cookie, &id);
    let of_server = |field: &str| each(&shown, field)[6].clone();
    assert_eq!(of_server("blocked"), ("server".into(), json!("cant_use")));
    assert_eq!(of_server("default"), ("server".into(), json!("off")));

    // One that is given folders needs no plugin installed. They are made when it is asked for.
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
fn without_a_project() {
    let (mut c, _, fake, ids) = core_with_sessions(&["claude"], &[]);
    let (cookie, why) = break_git(&mut c);
    let work = new_dir(&c, "work");
    put_row(&c, "claude", &dir_key(&work), "jira", false);
    fake.exclude("claude", &["jira"]);
    let id = start_ok(&c, &ids[0], &work);
    let shown = view(&c, &cookie, &id);
    assert_eq!(shown["project"], Value::Null);
    assert_eq!(shown["projectError"], why);
    assert_eq!(shown["restart"], false);
    let nothing = pairs(&[("jenkins", Value::Null), ("jira", Value::Null)]);
    assert_eq!(each(&shown, "set"), nothing);
    assert_eq!(each(&shown, "blocked"), nothing);

    // Nor when its folder is gone.
    end(&c, &id);
    fs::remove_dir_all(&work).unwrap();
    assert_eq!(view(&c, &cookie, &id)["project"], Value::Null);

    let r = browser(&c, &cookie, "GET", &session_path("01NOSUCH"), None);
    assert_error(&r, 404, "SESSION_NOT_FOUND");
}

#[test]
fn accounts_of_a_kind_share_what_is_set() {
    let (c, cookie, _, ids) = core_with_sessions(&["claude", "codex"], &[]);
    let other_dir = new_dir(&c, "home/.claude-other");
    sign_in_to(&other_dir);
    let same_kind = agent(&c, "claude", "C", Some(&other_dir));
    let work = new_dir(&c, "work");
    let first = start_ok(&c, &ids[0], &work);
    let second = start_ok(&c, &same_kind, &work);
    let other = start_ok(&c, &ids[1], &work);
    put_ok(&c, &cookie, &first, "jira", json!(false));
    let set = |id: &str| each(&view(&c, &cookie, id), "set")[1].1.clone();
    assert_eq!(set(&second), false);
    assert_eq!(set(&other), Value::Null);
    put_ok(&c, &cookie, &second, "jira", Value::Null);
    assert_eq!(set(&first), Value::Null);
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
    // What is still to be done there goes first.
    run(
        "INSERT INTO plugin_pending (agent_id, plugin, is_on, had_ours)
         SELECT id, 'JIRA', 1, 1 FROM agents",
    );
    assert_eq!(default(), "on");
    // Nobody knows: as the agent has it.
    run("DELETE FROM plugin_pending; DELETE FROM plugin_settings");
    assert_eq!(default(), "on");
    // The agent does not have the Hub's.
    run("INSERT INTO plugin_settings (agent_id, plugin, is_on) SELECT id, 'jira', 1 FROM agents");
    fake.take("claude", "jira");
    assert_eq!(default(), "off");
}

#[test]
fn changes_a_setting() {
    let (c, cookie, fake, ids) = core_with_sessions(&["claude"], &[]);
    let work = new_dir(&c, "work");
    let id = start_ok(&c, &ids[0], &work);
    let key = dir_key(&work);
    wait_until_listed(&c, &cookie, &work);
    let mut socket = events(&c);
    sent(&c, &mut socket);
    let calls = fake.calls();
    for (name, on, expected) in [
        ("jira", json!(true), vec![format!("{key} jira 1")]),
        ("JIRA", json!(false), vec![format!("{key} jira 0")]),
        ("Jira", Value::Null, vec![]),
        ("jira", Value::Null, vec![]),
    ] {
        put_ok(&c, &cookie, &id, name, on);
        assert_eq!(rows(&c), expected);
        let mut events = sent(&c, &mut socket);
        events.retain(|event| event["type"] == "plugins.changed");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["data"], json!({ "done": true }));
        assert!(jobs(&c, &cookie).is_empty());
    }
    assert_eq!(fake.calls(), calls);
}

#[test]
fn changes_that_are_refused() {
    let (mut c, cookie, fake, ids) = core_with_sessions(&["claude", "agy"], &[]);
    let work = new_dir(&c, "work");
    let id = start_ok(&c, &ids[0], &work);
    let with_folders = start_ok(&c, &ids[1], &work);
    wait_until_listed(&c, &cookie, &work);
    let mut socket = events(&c);
    sent(&c, &mut socket);

    let on = json!(true);
    let r = put(&c, &cookie, "01NOSUCH", "jira", on.clone());
    assert_error(&r, 404, "SESSION_NOT_FOUND");
    assert_error(&put(&c, &cookie, &id, "none", on.clone()), 404, "NOT_FOUND");
    let path = format!("{}/jira", session_path(&id));
    for body in ["{}", "[]", r#"{"on":"true"}"#, r#"{"on":1}"#] {
        let r = browser(&c, &cookie, "PUT", &path, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }

    // The folder that turns it on cannot be made.
    fake.use_folders("agy");
    fake.fail("agy", "convert", "agy cannot have it, me@example.com");
    let r = put(&c, &cookie, &with_folders, "jira", on.clone());
    assert_error(&r, 500, "INTERNAL");
    let message = r.json()["error"]["message"].clone();
    assert_eq!(message, "agy cannot have it, [email]");
    assert!(rows(&c).is_empty());
    let mut events = sent(&c, &mut socket);
    events.retain(|event| event["type"] == "plugins.changed");
    assert!(events.is_empty(), "{events:?}");
    // It is only made for what needs it.
    put_ok(&c, &cookie, &with_folders, "jira", Value::Null);
    assert!(names_in(&folder(&c, "off")).is_empty());
    put_ok(&c, &cookie, &with_folders, "jira", json!(false));
    assert_eq!(names_in(&folder(&c, "off")), ["jira"]);
    assert!(names_in(&folder(&c, "on")).is_empty());
    fake.mend("agy", "convert");
    put_ok(&c, &cookie, &with_folders, "jira", on.clone());
    assert_ready(&c, "jira");

    let (cookie, why) = break_git(&mut c);
    let id = start_ok(&c, &ids[0], &new_dir(&c, "unknown"));
    let before = rows(&c);
    let r = put(&c, &cookie, &id, "jira", on);
    assert_error(&r, 409, "NO_PROJECT");
    assert_eq!(r.json()["error"]["message"], why);
    assert_eq!(rows(&c), before);
}

#[test]
fn a_blocked_plugin_can_be_set() {
    let (c, cookie, fake, ids) = core_with_sessions(&["claude"], &[]);
    fake.exclude("claude", &["jira"]);
    let id = start_ok(&c, &ids[0], &new_dir(&c, "work"));
    let jira = |field: &str| each(&view(&c, &cookie, &id), field)[1].1.clone();
    assert_eq!(jira("blocked"), "excluded");
    put_ok(&c, &cookie, &id, "jira", json!(false));
    assert_eq!(jira("set"), false);
    assert_eq!(jira("blocked"), "excluded");
    put_ok(&c, &cookie, &id, "jira", Value::Null);
    assert_eq!(jira("set"), Value::Null);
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

#[test]
fn only_the_agents_own_files_are_written_to_the_project() {
    let (c, cookie, _, ids) = core_with_sessions(&["claude", "agy"], &["agy"]);
    let repo = new_repo(&c, "one");
    // Whatever this machine's user has Git ignore.
    sh(&repo, &["config", "core.excludesFile", "none"]);
    fs::write(repo.join("new.txt"), "new").unwrap();
    let look = || {
        let mut files = contents(&repo, &[]);
        let agents = [".git", ".claude", ".agents"];
        files.retain(|(rel, _)| !agents.iter().any(|folder| rel.starts_with(folder)));
        (files, sh(&repo, &["status", "--porcelain"]))
    };
    let before = look();
    assert_eq!(before.1, "?? new.txt");
    for agent in &ids {
        let id = start_ok(&c, agent, &repo);
        put_ok(&c, &cookie, &id, "jira", json!(true));
        put_ok(&c, &cookie, &id, "jenkins", json!(false));
        put_ok(&c, &cookie, &id, "jira", Value::Null);
        view(&c, &cookie, &id);
        end(&c, &id);
        resume_ok(&c, &id);
        assert_eq!(look(), before);
    }
    assert_eq!(look(), before);
}

#[test]
fn on_another_machine() {
    let (a, cookie, on_a, _) = core_with_sessions(&["claude"], &[]);
    let (b, _, _, ids) = core_with_sessions(&["claude"], &[]);
    connect_to(&a, "m1", &b);
    let work = new_dir(&b, "work");
    let id = start_ok(&b, &ids[0], &work);
    let there = session_path(&id).replacen("/api/", "/api/machines/m1/api/", 1);
    let jira = format!("{there}/jira");
    let off = Some(r#"{"on":false}"#);
    let calls = on_a.calls();

    for (method, path, body) in [("GET", &there, None), ("PUT", &jira, off)] {
        assert_error(&with_token(&a, method, path, body), 403, "BROWSER_ONLY");
    }
    assert!(rows(&b).is_empty());

    let r = browser(&a, &cookie, "PUT", &jira, off);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "set": false, "restart": true }));
    assert_eq!(rows(&b), [format!("{} jira 0", dir_key(&work))]);
    let r = browser(&a, &cookie, "GET", &there, None);
    assert_eq!(r.status, 200, "{}", r.body);
    let shown = r.json();
    assert_eq!(shown["agent"]["id"], ids[0].as_str());
    assert_eq!(each(&shown, "set")[1], ("jira".to_string(), json!(false)));

    assert!(rows(&a).is_empty());
    assert_eq!(on_a.calls(), calls);
}

/// Has the folder that turns `name` on look like one from an earlier packing.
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
    // Only what is old.
    view(&c, &cookie, &id);
    put_ok(&c, &cookie, &id, "jira", json!(true));
    assert_eq!(fake.converted().len(), made + 2);

    // One that cannot be made again serves as it is.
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
