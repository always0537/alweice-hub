use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use hub_agent_base::plugins::Marker;
use hub_base::testing::{Client, Resp, Socket, browser, eventually, next, try_connect, with_token};
use serde_json::{Value, json};

use super::fake_plugins::{Files, some_files};
use crate::inspect::inspect;
use crate::market::{Entry, Source};
use crate::package;

pub fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

pub fn sh(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(git());
    cmd.arg("-C").arg(dir);
    cmd.args([
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
    ]);
    cmd.args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]);
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        cmd.env_remove(var);
    }
    let out = cmd.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().unwrap_or("").trim().to_string()
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn file_url(path: &Path) -> String {
    let path = path.to_str().unwrap().replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

pub const LIST: &str = "/api/plugins/hub";
pub const JOBS: &str = "/api/plugins/jobs";
pub const CHECK: &str = "/api/plugins/check";
pub const MARKETPLACES: &str = "/api/plugins/marketplaces";
pub const INSTALLED: &str = "/api/plugins/installed";
pub const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
pub const SKILL: &str = "---\nname: a\n---\nDo it.\n";

pub fn jobs(c: &Client, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", JOBS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["jobs"].as_array().unwrap().clone()
}

pub fn job(c: &Client, cookie: &str, id: &str) -> Option<Value> {
    jobs(c, cookie).into_iter().find(|job| job["id"] == id)
}

pub fn post_marketplace(c: &Client, cookie: &str, url: &str) -> Resp {
    let body = json!({ "url": url }).to_string();
    browser(c, cookie, "POST", MARKETPLACES, Some(&body))
}

pub fn started(r: &Resp) -> String {
    assert_eq!(r.status, 202, "{}", r.body);
    let body = r.json();
    let id = body["job"].as_str().unwrap();
    assert_eq!(body, json!({ "job": id }));
    id.to_string()
}

pub fn ended(c: &Client, cookie: &str, id: &str) -> Option<Value> {
    let mut found = None;
    // Not `wait_until`: every look is a connection, and Windows runs out of them.
    eventually(Duration::from_secs(20), "the job to end", || {
        found = job(c, cookie, id);
        found.as_ref().is_none_or(|job| job["state"] == "failed")
    });
    found
}

pub fn names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let name = |e: std::io::Result<fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
    let mut names: Vec<String> = entries.map(name).collect();
    names.sort();
    names
}

pub fn events(c: &Client) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

pub fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

pub fn refresh(c: &Client, cookie: &str, id: &str) -> Resp {
    let path = format!("{MARKETPLACES}/{id}/refresh");
    browser(c, cookie, "POST", &path, Some("{}"))
}

pub fn list(c: &Client, cookie: &str) -> Value {
    let r = browser(c, cookie, "GET", LIST, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

pub fn outside(c: &Client, cookie: &str, agent: &str) -> Value {
    let path = format!("/api/plugins/outside/{agent}");
    let r = browser(c, cookie, "GET", &path, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

pub fn row(list: &Value, name: &str) -> Value {
    let rows = list["plugins"].as_array().unwrap();
    let mut rows = rows.iter().filter(|row| row["name"] == name);
    let row = rows.next().unwrap_or_else(|| panic!("no {name} in {list}"));
    assert!(rows.next().is_none(), "two {name} in {list}");
    row.clone()
}

pub fn states(list: &Value, name: &str) -> Vec<String> {
    let row = row(list, name);
    let agents = row["agents"].as_array().unwrap();
    let all = list["agents"].as_array().unwrap();
    assert_eq!(agents.len(), all.len());
    for (state, agent) in agents.iter().zip(all) {
        assert_eq!(state["id"], agent["id"]);
    }
    let text = |state: &Value| state["state"].as_str().unwrap().to_string();
    agents.iter().map(text).collect()
}

pub fn agent(c: &Client, kind: &str, name: &str, dir: Option<&Path>) -> String {
    let body = json!({ "kind": kind, "dir": dir, "name": name }).to_string();
    let r = with_token(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

pub type More = &'static [(&'static str, &'static str)];

pub const CANNOT: [(&str, More, &str); 7] = [
    (
        "with-agents",
        &[("skills/a/SKILL.md", SKILL), ("agents/x.md", "x")],
        "extras",
    ),
    (
        "needs-settings",
        &[("skills/a/SKILL.md", SKILL)],
        "settings",
    ),
    (
        "needs-others",
        &[("skills/a/SKILL.md", SKILL)],
        "dependencies",
    ),
    ("empty", &[("README.md", "x")], "empty"),
    ("npm", &[], "source"),
    ("missing", &[], "unreadable"),
    ("taken", &[("skills/a/SKILL.md", SKILL)], "same_name"),
];

/// Not as given: the temporary folder can have a short name on Windows.
pub fn as_git_says(dir: &Path, which: &str) -> PathBuf {
    let said = sh(dir, &["rev-parse", "--path-format=absolute", which]);
    hub_platform::normalize_dir(&said, Path::new("/")).unwrap()
}

pub fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

pub fn put_in_store(
    packed: &Path,
    store: &Path,
    market: &str,
    marketplace: &str,
    name: &str,
    files: &[(&str, &str)],
) {
    let dir = packed.join(name);
    for (rel, text) in files {
        write(&dir, rel, text);
    }
    let entry = Entry {
        name: name.to_string(),
        description: None,
        version: None,
        source: Source::Path(String::new()),
        overrides: Default::default(),
    };
    let found = inspect(&dir, &entry).unwrap();
    let marker = Marker {
        plugin: name.to_string(),
        marketplace: marketplace.to_string(),
        marketplace_name: "qa".to_string(),
        commit: "2de00883bd2be8b8578b46ab09baf2c8731376de".to_string(),
        packed_at: "2026-12-25T00:00:00Z".to_string(),
        hub: "01JHUB".to_string(),
        content: None,
    };
    package::package(&dir, &entry, &found, store, market, &marker).unwrap();
}

pub const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

pub fn versioned(version: &str) -> String {
    json!({ "version": version }).to_string()
}

pub fn files_of(version: &str, skill: &str) -> Files {
    let mut files = some_files();
    files.insert("plugin.json".into(), versioned(version));
    files.insert("skills/a/SKILL.md".into(), skill.into());
    files
}

pub fn failures(failed: Option<Value>) -> Value {
    let failed = failed.unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
    let failures = failed["failures"].as_array().unwrap().iter();
    failures
        .map(|f| json!([f["agent"], f["message"]]))
        .collect()
}

pub fn newer(version: Value) -> Value {
    json!({ "version": version, "blocked": null, "extras": [], "addsMcpServers": 0 })
}
