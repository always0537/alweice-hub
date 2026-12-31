#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::live::wait_until;
use common::machines::browser;
use common::plugins::{
    FakePlugins, LIST, Repo, SKILL, add, as_git_says, assert_error, core_with_agents_and, ended,
    jobs, own, started, write,
};
use common::{Resp, TestCore, sign_in};
use hub_agent::plugins::ProjectCopy;
use hub_platform::dir_key;
use serde_json::{Value, json};

const CLAUDE: &str = "claude";
const KINDS: [&str; 3] = [CLAUDE, "codex", "agy"];
const LOCAL: &str = ".claude/settings.local.json";

fn copy(name: &str, market: &str, enabled: bool, files: &[&str]) -> ProjectCopy {
    ProjectCopy {
        found: own(name, Some(market), "1.0.0", enabled),
        files: files.iter().map(|file| file.to_string()).collect(),
    }
}

fn new_repo(c: &TestCore, name: &str) -> PathBuf {
    let dir = Repo::new(c, name, &[("a.txt", "a")]).dir;
    as_git_says(&dir, "--show-toplevel")
}

fn key(root: &Path) -> String {
    match root.join(".git").exists() {
        true => dir_key(&root.join(".git")),
        false => dir_key(root),
    }
}

struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    market: String,
    root: PathBuf,
}

impl Hub {
    fn new() -> Hub {
        let (c, cookie, fake, ids) = core_with_agents_and(&KINDS, |c| {
            c.folders_poll = Some(Duration::from_millis(200));
        });
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
        let offered = json!({ "name": "qa", "plugins": [plugin("jira"), plugin("wiki")] });
        let files = ["jira/skills/a/SKILL.md", "wiki/skills/a/SKILL.md"].map(|path| (path, SKILL));
        let market = add(&c, &cookie, &Repo::market(&c, "qa", &offered, &files).url());
        let root = new_repo(&c, "one");
        let mut hub = Hub {
            c,
            cookie,
            fake,
            ids,
            market,
            root,
        };
        let root = hub.root.clone();
        hub.work_in(&[&root]);
        hub
    }

    fn work_in(&mut self, folders: &[&Path]) {
        self.c.stop();
        for folder in folders {
            let sql =
                "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                       VALUES (?1, ?2, ?1, ?3, 'x', 1)";
            let cwd = folder.to_string_lossy().into_owned();
            let row = (key(folder), &self.ids[0], cwd);
            self.c.db().execute(sql, row).unwrap();
        }
        self.restart();
        for folder in folders {
            self.wait_for_project(folder);
        }
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    fn wait_for_project(&self, root: &Path) {
        wait_until("the project to be listed", || self.project(root).is_some());
    }

    fn project(&self, root: &Path) -> Option<Value> {
        let projects = self.get(LIST).json()["projects"].clone();
        let mut projects = projects.as_array().unwrap().iter();
        let project = projects.find(|project| project["key"] == key(root));
        project.cloned()
    }

    fn get(&self, path: &str) -> Resp {
        browser(&self.c, &self.cookie, "GET", path, None)
    }

    fn post(&self, body: &Value) -> Resp {
        let path = "/api/plugins/move";
        browser(&self.c, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    fn body(&self, plugin: &str, root: &Path) -> Value {
        json!({ "marketplace": self.market, "plugin": plugin, "agents": [self.ids[0]],
                "project": key(root) })
    }
}

const MINE: &str = r#"{"model":"opus","enabledPlugins":{"jira@qa":true}}"#;

impl Hub {
    fn with_own(on: bool) -> (Hub, PathBuf) {
        let mut hub = Hub::new();
        let other = new_repo(&hub.c, "two");
        hub.work_in(&[&other]);
        for root in [&hub.root, &other] {
            let own = copy("jira", "qa", on, &[LOCAL]);
            hub.fake.put_in_project(CLAUDE, root, own);
        }
        write(&hub.root, LOCAL, MINE);
        (hub, other)
    }

    fn start(&self) -> String {
        started(&self.post(&self.body("jira", &self.root)))
    }

    fn ended(&self, job: &str) -> Option<Value> {
        ended(&self.c, &self.cookie, job)
    }

    fn rows(&self, sql: &str) -> Vec<String> {
        let db = self.c.db();
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn set(&self) -> Vec<String> {
        self.rows(
            "SELECT kind || ' ' || project_key || ' ' || plugin || ' ' || is_on
             FROM project_switches ORDER BY 1",
        )
    }

    fn settings(&self) -> Vec<String> {
        self.rows(
            "SELECT coalesce((SELECT CAST(is_on AS TEXT) FROM plugin_settings
                              WHERE agent_id = agents.id AND plugin = 'jira'), '-')
             FROM agents ORDER BY agents.name",
        )
    }

    fn pending(&self) -> Vec<String> {
        self.rows("SELECT agent_id || ' ' || error FROM plugin_pending")
    }

    fn jira_on(&self) -> String {
        format!("{CLAUDE} {} jira 1", key(&self.root))
    }

    fn in_file(&self) -> Option<bool> {
        let text = fs::read_to_string(self.root.join(LOCAL)).ok()?;
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["model"], "opus", "{text}");
        assert_eq!(file["enabledPlugins"]["jira@qa"], true, "{text}");
        let hub_id = hub_core::store::hub_id(&self.c.db()).unwrap().unwrap();
        let market = hub_id[hub_id.len() - 6..].to_lowercase();
        file["enabledPlugins"][format!("jira@alweice-hub-{market}")].as_bool()
    }

    fn has_own(&self) -> bool {
        !self.fake.in_project(CLAUDE, &self.root).is_empty()
    }

    fn assert_one(&self, when: &str) {
        let has_ours = self.fake.ours(CLAUDE, "jira").is_some() && self.in_file() == Some(true);
        assert!(self.has_own() || has_ours, "{when}");
    }

    fn assert_moved(&self, other: &Path, when: &str) {
        assert!(!self.has_own(), "{when}");
        assert_eq!(self.set(), [self.jira_on()], "{when}");
        assert_eq!(self.in_file(), Some(true), "{when}");
        let has = KINDS.map(|kind| self.fake.ours(kind, "jira"));
        assert_eq!(has, [Some(false), Some(false), None], "{when}");
        assert_eq!(self.settings(), ["0", "0", "0"], "{when}");
        assert_eq!(self.pending(), [""; 0], "{when}");
        assert_eq!(self.fake.in_project(CLAUDE, other).len(), 1, "{when}");
        assert!(!other.join(".claude").exists(), "{when}");
    }
}

#[test]
fn moves_a_projects_copy() {
    let (hub, other) = Hub::with_own(true);
    let held = hub.fake.hold(CLAUDE, "remove_project");
    let before = hub.fake.calls().len();
    let id = hub.start();
    wait_until("the removal", || {
        hub.fake.has_waited(CLAUDE, "remove_project")
    });
    assert!(hub.has_own());
    assert_eq!(hub.in_file(), Some(true));
    assert_eq!(hub.fake.ours(CLAUDE, "jira"), Some(false));
    held.add_permits(1);
    assert_eq!(hub.ended(&id), None);
    hub.assert_moved(&other, "moved");
    let calls = hub.fake.calls().split_off(before);
    let removed = calls.iter().filter(|call| call.contains("remove"));
    assert_eq!(
        removed.collect::<Vec<_>>(),
        ["claude remove_project jira qa"]
    );
    assert_error(
        &hub.post(&hub.body("jira", &hub.root)),
        409,
        "NOTHING_TO_MOVE",
    );
}

const STEPS: [(&str, &str); 5] = [
    (CLAUDE, "install_copy"),
    (CLAUDE, "install_copy done"),
    ("codex", "install_copy"),
    (CLAUDE, "remove_project"),
    (CLAUDE, "remove_project done"),
];

#[test]
fn goes_on_when_pressed_again() {
    std::thread::scope(|s| {
        for (kind, method) in STEPS {
            s.spawn(move || {
                let (mut hub, other) = Hub::with_own(true);
                let held = hub.fake.hold(kind, method);
                hub.start();
                wait_until(method, || hub.fake.has_waited(kind, method));
                hub.assert_one(method);
                hub.c.stop();
                held.add_permits(99);
                hub.assert_one(method);
                hub.restart();
                hub.wait_for_project(&hub.root);
                wait_until("the start to go on", || {
                    jobs(&hub.c, &hub.cookie).is_empty()
                });
                hub.assert_one(method);
                press_again(&hub, method);
                hub.assert_moved(&other, method);
            });
        }
    });
}

fn press_again(hub: &Hub, when: &str) {
    let r = hub.post(&hub.body("jira", &hub.root));
    if hub.has_own() {
        assert_eq!(hub.ended(&started(&r)), None, "{when}");
    } else {
        assert_error(&r, 409, "NOTHING_TO_MOVE");
    }
}
