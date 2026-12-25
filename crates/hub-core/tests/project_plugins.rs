//! The plugins of one project in one agent (PRD-54): keeping them, the folders some agents are
//! given, and starting agents with them. The agents' plugins are in memory
//! (`common::plugins`) and their sessions run on the script driver; no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::live::{calls, live, script_path, send, wait_until, write_script};
use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, agent, assert_error, core_with_agents,
    core_with_agents_and, default_dir, ended, names_in, plugins_dir, sh, started, store,
};
use common::{Resp, TestCore, files_under};
use hub_platform::dir_key;
use hub_platform::testing::write_failing_cli;
use serde_json::{Value, json};

/// Adds a marketplace that offers each of `plugins`; its id.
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

/// Installs `plugin`, which works.
fn install_ok(c: &TestCore, cookie: &str, market: &str, plugin: &str) {
    let id = started(&install(c, cookie, market, plugin));
    assert_eq!(ended(c, cookie, &id), None);
}

/// Removes `plugin`; how the job failed.
fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Option<Value> {
    let r = browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None);
    ended(c, cookie, &started(&r))
}

/// Writes a project's setting straight into the database.
fn put_row(c: &TestCore, agent: &str, project: &str, plugin: &str, on: bool) {
    c.db()
        .execute(
            "INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
             VALUES (?1, ?2, ?3, ?4)",
            (agent, project, plugin, on),
        )
        .unwrap();
}

/// Everything set, as `project plugin on`.
fn rows(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut rows = db
        .prepare(
            "SELECT project_key || ' ' || plugin || ' ' || is_on FROM project_plugins ORDER BY 1",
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
    let (c, cookie, fake, ids, _) = core_with_plugins(&["claude", "codex"]);
    put_row(&c, &ids[0], "one", "jira", true);
    put_row(&c, &ids[1], "two", "JIRA", false);
    put_row(&c, &ids[1], "two", "jenkins", false);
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
    let (c, cookie, _, ids) = core_with_agents(&["claude"]);
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    put_row(&c, &ids[0], "one", "Jira", false);
    put_row(&c, &ids[0], "two", "jira", true);
    put_row(&c, &ids[0], "two", "jenkins", true);
    install_ok(&c, &cookie, &market, "jira");
    assert_eq!(rows(&c), ["two jenkins 1"]);

    // They cannot be forgotten: nothing is installed.
    c.db()
        .execute("ALTER TABLE project_plugins RENAME TO away", [])
        .unwrap();
    let id = started(&install(&c, &cookie, &market, "jenkins"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "INTERNAL");
    assert_eq!(names_in(&store(&c).join("plugins")), ["jira"]);
}

/// `<data folder>/plugins/projects/<rel>`.
fn folder(c: &TestCore, rel: &str) -> PathBuf {
    plugins_dir(c, "projects").join(rel)
}

/// Where the plugin `name` is in the folder that turns it on.
fn plugin_on(c: &TestCore, name: &str) -> PathBuf {
    folder(c, "on")
        .join(name)
        .join(".agents/plugins")
        .join(name)
}

fn off_file(c: &TestCore, name: &str) -> PathBuf {
    folder(c, "off").join(name).join(".agents/plugins.json")
}

/// Every file under `dir` but those of `except`, by its path, with its content.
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

/// Both folders of `name` are right.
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

/// A core whose sessions run on the script driver, with an agent of each of `kinds` signed in,
/// and `jira` and `jenkins` installed in them; the kinds in `with_folders` are given folders.
fn core_with_sessions(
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

/// Starts a session of the agent in `cwd`.
fn start(c: &TestCore, agent: &str, cwd: &Path) -> Resp {
    // An agent's sessions have different ids.
    let id = format!("aaaaaaaa-0000-4000-8000-{:012}", calls(c).len() + 1);
    write_script(c, live(json!({ "agentSessionId": id }), json!({})));
    let body = json!({ "agentId": agent, "cwd": cwd, "text": "" }).to_string();
    send(c, "POST", "/api/sessions", Some(&body))
}

/// Starts a session, which works; its id.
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

/// The plugins the last session was started with; `null` when it was given none.
fn given(c: &TestCore) -> Value {
    starts(c).last().unwrap()["plugins"].clone()
}

/// A folder beside the core's.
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
    put_row(&c, &ids[0], &key, "jira", false);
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
    put_row(&c, &ids[0], &key, "jenkins", true);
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
fn only_this_project_and_agent() {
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
    put_row(&c, &ids[0], &repo_key(&repo), "jira", false);
    for (agent, cwd, is_given) in [
        (&ids[0], &repo, true),
        (&ids[0], &linked, true),
        (&ids[0], &deep, true),
        (&ids[0], &other, false),
        (&ids[1], &repo, false),
        (&same_kind, &repo, false),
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
    put_row(&c, &ids[0], &dir_key(&work), "jira", false);
    let id = start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": false }));
    end(&c, &id);
    wait_until("the folder to be known", || {
        common::live::list(&c)[0]["folder"]["kind"] == "plain"
    });

    // Nobody can tell which project it is: as if nothing were set.
    let bin = new_dir(&c, "failing-git");
    let why = "fatal: detected dubious ownership in repository";
    c.git = Some(write_failing_cli(&bin, "git", why, 128).unwrap());
    c.restart();
    let unknown = new_dir(&c, "unknown");
    put_row(&c, &ids[0], &dir_key(&unknown), "jira", false);
    start_ok(&c, &ids[0], &unknown);
    assert_eq!(given(&c), Value::Null);
    assert!(log(&c).contains(why), "{}", log(&c));
    // Known from before.
    start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": false }));

    c.db()
        .execute("ALTER TABLE project_plugins RENAME TO away", [])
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
    for id in &ids {
        put_row(&c, id, &dir_key(&work), "jira", false);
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
        .execute("UPDATE project_plugins SET is_on = 1", [])
        .unwrap();
    start_ok(&c, &ids[0], &work);
    assert_eq!(given(&c)["switches"], json!({ "jira": true }));
}
