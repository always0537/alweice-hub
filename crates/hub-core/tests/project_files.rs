#![cfg(feature = "test-hooks")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::live::{calls, live, script_path, send, wait_until, write_script};
use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, as_git_says, core_with_agents_and, default_dir,
    ended, sh, started,
};
use common::{TestCore, files_under, sign_in};
use hub_platform::dir_key;
use serde_json::{Value, json};

fn core(
    kinds: &[&str],
    configure: impl FnOnce(&mut TestCore),
) -> (TestCore, String, FakePlugins, Vec<String>) {
    let (c, cookie, fake, ids) = core_with_agents_and(kinds, |c| {
        c.session_script = Some(script_path(c));
        configure(c);
    });
    for kind in kinds {
        sign_in_to(&default_dir(&c, kind));
    }
    (c, cookie, fake, ids)
}

fn sign_in_to(dir: &Path) {
    let token = "antigravity-cli/antigravity-oauth-token";
    for file in [".credentials.json", "auth.json", token] {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), "").unwrap();
    }
}

fn start(c: &TestCore, agent: &str, cwd: &Path) -> String {
    let id = format!("aaaaaaaa-0000-4000-8000-{:012}", calls(c).len() + 1);
    write_script(c, live(json!({ "agentSessionId": id }), json!({})));
    let body = json!({ "agentId": agent, "cwd": cwd, "text": "" }).to_string();
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn new_dir(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.dir.path().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_repo(c: &TestCore, name: &str) -> PathBuf {
    let dir = Repo::new(c, name, &[("a.txt", "a")]).dir;
    sh(&dir, &["config", "core.excludesFile", "none"]);
    as_git_says(&dir, "--show-toplevel")
}

fn key(root: &Path) -> String {
    match root.join(".git").exists() {
        true => dir_key(&root.join(".git")),
        false => dir_key(root),
    }
}

fn projects(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", "/api/plugins/hub", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["projects"].as_array().unwrap().clone()
}

const CLAUDE: &str = ".claude/settings.local.json";
const CODEX: &str = ".codex/config.toml";
const NAMES: &str = ".agents/plugins.json";
const KINDS: [&str; 3] = ["claude", "codex", "agy"];

struct Hub {
    c: TestCore,
    cookie: String,
    ids: Vec<String>,
    market: String,
}

impl Hub {
    fn new() -> Hub {
        let (c, cookie, fake, ids) = core(&KINDS, |c| {
            c.plugin_sync = Some(Duration::from_millis(200));
        });
        fake.use_folders("agy");
        let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
        let offered = json!({ "name": "qa", "plugins": [plugin("jira"), plugin("wiki")] });
        let files = ["jira/skills/a/SKILL.md", "wiki/skills/a/SKILL.md"].map(|path| (path, SKILL));
        let repo = Repo::market(&c, "qa", &offered, &files);
        let market = add(&c, &cookie, &repo.url());
        let hub = Hub {
            c,
            cookie,
            ids,
            market,
        };
        hub.install("jira");
        hub.install("wiki");
        hub
    }

    fn install(&self, plugin: &str) {
        let body = json!({ "marketplace": self.market, "plugin": plugin }).to_string();
        let r = browser(&self.c, &self.cookie, "POST", INSTALLED, Some(&body));
        assert_eq!(ended(&self.c, &self.cookie, &started(&r)), None);
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    fn set(&self, kind: &str, root: &Path, plugin: &str, on: bool) {
        let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                   VALUES (?1, ?2, ?3, ?4)
                   ON CONFLICT DO UPDATE SET is_on = excluded.is_on";
        let row = (kind, key(root), plugin, on);
        self.c.db().execute(sql, row).unwrap();
    }

    fn all_off(&self, root: &Path) {
        for kind in KINDS {
            self.set(kind, root, "jira", false);
        }
    }

    fn off_files(&self) -> [(&'static str, String); 3] {
        let hub_id = hub_core::store::hub_id(&self.c.db()).unwrap().unwrap();
        let market = hub_id[hub_id.len() - 6..].to_lowercase();
        let id = format!("jira@alweice-hub-{market}");
        [
            (
                CLAUDE,
                format!("{:#}\n", json!({ "enabledPlugins": { &id: false } })),
            ),
            (CODEX, format!("[plugins.\"{id}\"]\nenabled = false\n")),
            (NAMES, format!("{:#}\n", json!({ "exclude": ["jira"] }))),
        ]
    }

    fn is_all_off(&self, root: &Path) -> bool {
        let mut files = self.off_files().into_iter();
        files.all(|(file, text)| read(root, file).as_ref() == Some(&text))
    }

    fn left(&self) -> Vec<(String, String)> {
        let db = self.c.db();
        let sql = "SELECT kind, project_key FROM project_files ORDER BY 1, 2";
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn problems(&self, root: &Path) -> Value {
        let projects = projects(&self.c, &self.cookie);
        let mut projects = projects.into_iter();
        let project = projects.find(|project| project["key"] == key(root));
        project.map_or(Value::Null, |project| project["problems"].clone())
    }

    fn wait_for_problems(&self, root: &Path, expected: &Value) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let shown = self.problems(root);
            if shown == *expected {
                return;
            }
            assert!(Instant::now() < deadline, "{shown}, not {expected}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_for_a_look(&self, other: &Path) {
        for _ in 0..2 {
            fs::remove_file(other.join(CLAUDE)).unwrap();
            wait_until("a look", || other.join(CLAUDE).exists());
        }
    }

    fn other(&self) -> PathBuf {
        let other = new_dir(&self.c, "other");
        self.set("claude", &other, "jira", false);
        start(&self.c, &self.ids[0], &other);
        wait_until("the other project", || other.join(CLAUDE).exists());
        other
    }
}

fn read(root: &Path, rel: &str) -> Option<String> {
    fs::read_to_string(root.join(rel)).ok()
}

fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let files = files_under(dir).into_iter();
    let files = files.filter(|file| !file.components().any(|part| part.as_os_str() == ".git"));
    files
        .map(|file| (file.clone(), fs::read(&file).unwrap()))
        .collect()
}

#[test]
fn a_new_project_gets_its_files() {
    let mut hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    let untouched = contents(&repo);
    hub.all_off(&repo);
    hub.set("agy", &repo, "wiki", true);
    start(&hub.c, &hub.ids[0], &repo);
    let wiki = ".agents/plugins/wiki/skills/a/SKILL.md";
    wait_until("the files", || {
        hub.is_all_off(&repo) && repo.join(wiki).exists() && hub.left().len() == 3
    });
    assert_eq!(read(&repo, wiki).unwrap(), SKILL);
    hub.wait_for_problems(&repo, &json!({ "codex": ["untrusted"] }));

    hub.c.stop();
    fs::remove_file(repo.join(CLAUDE)).unwrap();
    fs::remove_dir_all(repo.join(".agents")).unwrap();
    hub.restart();
    wait_until("the files", || {
        hub.is_all_off(&repo) && repo.join(wiki).exists()
    });

    hub.c
        .db()
        .execute("DELETE FROM project_switches", [])
        .unwrap();
    wait_until("nothing to be left", || hub.left().is_empty());
    assert_eq!(contents(&repo), untouched);
    for folder in [".claude", ".codex", ".agents"] {
        assert!(!repo.join(folder).exists(), "{folder}");
    }
}

#[test]
fn writes_only_in_listed_projects() {
    let hub = Hub::new();
    let unlisted = new_repo(&hub.c, "unlisted");
    let folder = new_dir(&hub.c, "folder");
    let before = contents(hub.c.dir.path().join("repos").as_path());
    hub.all_off(&unlisted);
    hub.all_off(&folder);
    let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES ('claude', ?1, 'jira', 0)";
    let path = folder.join("../folder");
    hub.c.db().execute(sql, [path.to_str().unwrap()]).unwrap();
    let other = hub.other();
    hub.wait_for_a_look(&other);
    assert!(files_under(&folder).is_empty());
    assert_eq!(contents(hub.c.dir.path().join("repos").as_path()), before);
    assert_eq!(hub.left(), [("claude".to_string(), key(&other))]);
}
