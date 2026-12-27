//! The plugins an agent has for one project only (PRD-64): listing them, and moving them to the
//! Hub. The projects are real Git repositories in the test's folder; the agents' plugins are in
//! memory (`common::plugins`), but what is written to a project is written as the real adapters do.
//! No real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::live::wait_until;
use common::machines::browser;
use common::plugins::{
    CANNOT, FakePlugins, LIST, MARKETPLACES, NotedGit, Repo, SKILL, add, assert_error,
    core_with_agents_and, default_dir, ended, file_url, found, install as put_in_store, jobs,
    marketplaces, offer_what_cannot, outside, own, sh, started, write,
};
use common::{Resp, TestCore, files_under, sign_in};
use hub_agent::plugins::{Found, ProjectCopy};
use hub_platform::dir_key;
use serde_json::{Value, json};

/// The only kind a project's plugin can be moved in.
const CLAUDE: &str = "claude";
const KINDS: [&str; 3] = [CLAUDE, "codex", "agy"];
const LOCAL: &str = ".claude/settings.local.json";
const TEAM: &str = ".claude/settings.json";

/// The user's own plugin `name` from `market`, installed for one project as `files` say.
fn copy(name: &str, market: &str, enabled: bool, files: &[&str]) -> ProjectCopy {
    ProjectCopy {
        found: own(name, Some(market), "1.0.0", enabled),
        files: files.iter().map(|file| file.to_string()).collect(),
    }
}

/// The key of the project at `root`.
fn key(root: &Path) -> String {
    match root.join(".git").exists() {
        true => dir_key(&root.join(".git")),
        false => dir_key(root),
    }
}

/// `key` as it goes into an address.
fn encoded(key: &str) -> String {
    let bytes = key.bytes().map(|byte| format!("%{byte:02X}"));
    bytes.collect()
}

/// An agent of each of [`KINDS`], the marketplace `qa`, which offers `jira` and `wiki`, and the
/// project `root` with a session. Nothing is installed.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    /// The id of the marketplace.
    market: String,
    git: NotedGit,
    root: PathBuf,
}

impl Hub {
    fn new() -> Hub {
        let mut git = None;
        let (c, cookie, fake, ids) = core_with_agents_and(&KINDS, |c| {
            let noted = NotedGit::new(c);
            c.git = Some(noted.path.clone());
            git = Some(noted);
            // On a busy machine git can take too long, and is asked again only some looks later.
            c.folders_poll = Some(Duration::from_millis(200));
        });
        fake.have_one_per_name("agy");
        let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
        let offered = json!({ "name": "qa", "plugins": [plugin("jira"), plugin("wiki")] });
        let files = ["jira/skills/a/SKILL.md", "wiki/skills/a/SKILL.md"].map(|path| (path, SKILL));
        let market = add(&c, &cookie, &Repo::market(&c, "qa", &offered, &files).url());
        let root = Repo::new(&c, "one", &[("a.txt", "a")]).dir;
        let mut hub = Hub {
            c,
            cookie,
            fake,
            ids,
            market,
            git: git.unwrap(),
            root,
        };
        let root = hub.root.clone();
        hub.work_in(&[&root]);
        hub
    }

    /// Has a session in each of `folders`.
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

    /// The project at `root` in the Hub's list.
    fn project(&self, root: &Path) -> Option<Value> {
        let projects = self.get(LIST).json()["projects"].clone();
        let mut projects = projects.as_array().unwrap().iter();
        let project = projects.find(|project| project["key"] == key(root));
        project.cloned()
    }

    fn get(&self, path: &str) -> Resp {
        browser(&self.c, &self.cookie, "GET", path, None)
    }

    fn ask(&self, agent: usize, root: &Path) -> Resp {
        let (id, key) = (&self.ids[agent], encoded(&key(root)));
        self.get(&format!("/api/plugins/outside/{id}?project={key}"))
    }

    /// Everything that is listed for the project at `root`, each with either `move` or `blocked`.
    fn listed(&self, agent: usize, root: &Path) -> Vec<Value> {
        let r = self.ask(agent, root);
        assert_eq!(r.status, 200, "{}", r.body);
        let body = r.json();
        assert_eq!(body["error"], Value::Null);
        let rows = body["plugins"].as_array().unwrap().clone();
        for row in &rows {
            assert_ne!(row["move"].is_null(), row["blocked"].is_null(), "{row}");
            let has_extras = row["extras"] != json!([]);
            assert_eq!(has_extras, row["blocked"] == "extras", "{row}");
        }
        rows
    }

    /// `name: blocked` of each plugin only the project at `root` has, or `name: move`.
    fn blocked_in(&self, agent: usize, root: &Path) -> Vec<String> {
        let rows = self.listed(agent, root).into_iter();
        let rows = rows.filter(|row| row["project"] == true);
        let text = |row: Value| {
            let why = row["blocked"].as_str().unwrap_or("move").to_string();
            format!("{}: {why}", row["name"].as_str().unwrap())
        };
        rows.map(text).collect()
    }

    fn blocked(&self) -> Vec<String> {
        self.blocked_in(0, &self.root)
    }

    fn post(&self, body: &Value) -> Resp {
        let path = "/api/plugins/move";
        browser(&self.c, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    /// What moves `plugin` of the project at `root`.
    fn body(&self, plugin: &str, root: &Path) -> Value {
        json!({ "marketplace": self.market, "plugin": plugin, "agents": [self.ids[0]],
                "project": key(root) })
    }

    fn put(&self, copy: ProjectCopy) {
        self.fake.put_in_project(CLAUDE, &self.root, copy);
    }
}

#[test]
fn lists_the_projects_own() {
    let hub = Hub::new();
    let mine = own("wiki", Some("elsewhere"), "0.9.0", true);
    hub.fake.put(CLAUDE, mine);
    hub.put(copy("wiki", "qa", false, &[TEAM]));
    hub.put(copy("jira", "qa", true, &[LOCAL, TEAM]));
    hub.fake.save_data(CLAUDE, "jira", "qa");
    let calls = hub.fake.calls().len();
    let before = outside(&hub.c, &hub.cookie, &hub.ids[0]);
    let of_account = json!({ "name": "wiki", "marketplace": "elsewhere", "version": "0.9.0",
                             "enabled": true, "kind": "own", "project": false, "move": null,
                             "blocked": "no_marketplace", "extras": [] });
    assert_eq!(before, json!({ "error": null, "plugins": [of_account] }));
    assert_eq!(hub.fake.calls()[calls..], ["claude list"]);

    let to_move = json!({ "marketplace": hub.market, "plugin": "jira", "version": null,
                          "unchecked": false, "savedData": true, "unknownSource": false,
                          "alsoHub": false, "stays": null, "others": [hub.ids[1], hub.ids[2]] });
    let jira = json!({ "name": "jira", "marketplace": "qa", "version": "1.0.0", "enabled": true,
                       "kind": "own", "project": true, "move": to_move, "blocked": null,
                       "extras": [] });
    let wiki = json!({ "name": "wiki", "marketplace": "qa", "version": "1.0.0", "enabled": false,
                       "kind": "own", "project": true, "move": null, "blocked": "own_copy",
                       "extras": [] });
    let ls_files = |from: usize| {
        let runs = hub.git.runs().split_off(from).into_iter();
        runs.filter(|run| run.contains("ls-files")).count()
    };
    let runs = hub.git.runs().len();
    assert_eq!(hub.listed(0, &hub.root), [of_account.clone(), jira, wiki]);
    assert_eq!(ls_files(runs), 1);

    // Both lists are asked for at once.
    let lists = ["list", "list_project"].map(|method| (method, hub.fake.hold(CLAUDE, method)));
    std::thread::scope(|s| {
        let slow = s.spawn(|| hub.listed(0, &hub.root));
        for (method, _) in &lists {
            wait_until(method, || hub.fake.has_waited(CLAUDE, method));
        }
        lists.iter().for_each(|(_, held)| held.add_permits(9));
        assert_eq!(slow.join().unwrap().len(), 3);
    });

    // What the store has is what the project would get, and nobody else gets it.
    put_in_store(&hub.c, &hub.market, "jira", &[("skills/a/SKILL.md", SKILL)]);
    hub.fake.put(CLAUDE, found("jira", true, false));
    let rows = hub.listed(0, &hub.root);
    assert_eq!(rows[1]["move"]["alsoHub"], true);
    assert_eq!(rows[1]["move"]["others"], json!([]));

    // Nothing is there for this one: git is not asked.
    hub.fake.clear_project(CLAUDE, &hub.root);
    let runs = hub.git.runs().len();
    assert_eq!(hub.listed(0, &hub.root), [of_account]);
    assert_eq!(ls_files(runs), 0);

    hub.fake.fail(CLAUDE, "list_project", "it cannot be read");
    let r = hub.ask(0, &hub.root);
    let failed = json!({ "error": "it cannot be read", "plugins": [] });
    assert_eq!(r.json(), failed);
}

#[test]
fn why_a_projects_copy_cannot_be_moved() {
    let mut hub = Hub::new();
    offer_what_cannot(&hub.c, &hub.cookie);
    for (name, ..) in CANNOT {
        hub.put(copy(name, "more", true, &[LOCAL]));
    }
    let of_market = CANNOT.iter().map(|(name, _, why)| format!("{name}: {why}"));
    let mut of_market: Vec<String> = of_market.collect();
    of_market.sort();
    assert_eq!(hub.blocked(), of_market);

    // What is in the way in the project goes before that, or after it.
    write(&hub.root, TEAM, "{}");
    sh(&hub.root, &["add", TEAM]);
    hub.fake.clear_project(CLAUDE, &hub.root);
    let other_hub = |files: &[&str]| {
        let mut other = copy("a", "alweice-hub-zq81", true, files);
        other.found.from_other_hub = true;
        other
    };
    hub.put(other_hub(&[]));
    hub.put(other_hub(&[TEAM]));
    hub.put(copy("b", "nobodys", true, &[LOCAL, TEAM]));
    hub.put(copy("c", "nobodys", true, &[LOCAL]));
    hub.put(copy("d", "qa", true, &[LOCAL]));
    hub.put(copy("wiki", "qa", true, &[LOCAL]));
    hub.put(copy("jira", "qa", true, &[LOCAL]));
    hub.fake.put(CLAUDE, own("wiki", Some("qa"), "1.0.0", true));
    let first = [
        "a: agent_folder",
        "a: other_hub",
        "b: tracked",
        "c: no_marketplace",
        "d: not_offered",
    ];
    let and = |rest: [&str; 2]| {
        let all = first.iter().chain(&rest);
        all.map(|row| row.to_string()).collect::<Vec<String>>()
    };
    assert_eq!(hub.blocked(), and(["jira: move", "wiki: own_copy"]));
    for (makes, code) in [
        ("busy", "busy"),
        ("link", "link"),
        ("the disk is full", "failed"),
    ] {
        hub.fake.fail(CLAUDE, "plan_project", makes);
        let jira = format!("jira: {code}");
        assert_eq!(hub.blocked(), and([&jira, "wiki: own_copy"]));
    }
    hub.fake.mend(CLAUDE, "plan_project");
    write(&hub.root, LOCAL, "{ // mine\n}");
    let unreadable = "jira: project_unreadable";
    assert_eq!(hub.blocked(), and([unreadable, "wiki: own_copy"]));
    write(&hub.root, LOCAL, "{}");
    sh(&hub.root, &["add", "-f", LOCAL]);
    hub.fake.clear_project(CLAUDE, &hub.root);
    hub.put(copy("jira", "qa", true, &[TEAM]));
    assert_eq!(hub.blocked(), ["jira: tracked"]);
    sh(&hub.root, &["rm", "-q", "--cached", TEAM]);
    // The Hub would write to the other file.
    assert_eq!(hub.blocked(), ["jira: tracked"]);
    sh(&hub.root, &["rm", "-q", "--cached", LOCAL]);
    assert_eq!(hub.blocked(), ["jira: move"]);

    // The Hub's own is there: the user's in the account is in nobody's way.
    hub.fake
        .put(CLAUDE, own("jira", Some("elsewhere"), "1.0.0", true));
    assert_eq!(hub.blocked(), ["jira: own_copy"]);
    put_in_store(&hub.c, &hub.market, "jira", &[("skills/a/SKILL.md", SKILL)]);
    hub.fake.put(CLAUDE, found("jira", true, false));
    assert_eq!(hub.blocked(), ["jira: move"]);

    // What a folder of the project is for an agent that reads those.
    let folder = ProjectCopy {
        found: Found {
            marketplace: None,
            ..own("jira", None, "1.0.0", true)
        },
        files: Vec::new(),
    };
    hub.fake.put_in_project("agy", &hub.root, folder);
    assert_eq!(hub.blocked_in(2, &hub.root), ["jira: agent_folder"]);

    // Someone works in their home folder; and one whose folder is away.
    let home = hub.c.home();
    let away = hub.c.dir.path().join("away");
    fs::create_dir(&away).unwrap();
    hub.work_in(&[&home, &away]);
    assert!(default_dir(&hub.c, CLAUDE).starts_with(&home));
    let wiki = || copy("wiki", "qa", true, &[LOCAL]);
    hub.fake.reset(CLAUDE);
    for root in [&home, &away] {
        hub.fake.put_in_project(CLAUDE, root, wiki());
    }
    assert_eq!(hub.blocked_in(0, &home), ["wiki: account_folder"]);
    assert_eq!(hub.blocked_in(0, &away), ["wiki: move"]);
    fs::remove_dir(&away).unwrap();
    let id = encoded(&dir_key(&away));
    let r = hub.get(&format!("/api/plugins/outside/{}?project={id}", hub.ids[0]));
    assert_eq!(r.json()["plugins"][0]["blocked"], "missing", "{}", r.body);

    // The agent would not load it.
    let mcp = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", mcp)];
    put_in_store(&hub.c, &hub.market, "wiki", &files);
    hub.fake.cannot_use(CLAUDE, "odd");
    hub.fake.put_in_project(CLAUDE, &hub.root, wiki());
    assert_eq!(hub.blocked(), ["jira: move", "wiki: cant_use"]);
}

#[test]
fn only_a_listed_project() {
    let hub = Hub::new();
    let nobodys = Repo::new(&hub.c, "nobodys", &[("a.txt", "a")]).dir;
    hub.fake
        .put_in_project(CLAUDE, &nobodys, copy("jira", "qa", true, &[LOCAL]));
    let calls = hub.fake.calls();
    assert_error(&hub.ask(0, &nobodys), 404, "NOT_FOUND");
    let id = &hub.ids[0];
    // Its folder is not its key.
    let root = encoded(&dir_key(&hub.root));
    for project in [root.as_str(), ""] {
        let r = hub.get(&format!("/api/plugins/outside/{id}?project={project}"));
        assert_error(&r, 404, "NOT_FOUND");
    }
    let there = encoded(&key(&hub.root));
    let r = hub.get(&format!("/api/plugins/outside/none?project={there}"));
    assert_error(&r, 404, "NOT_FOUND");
    assert_eq!(hub.fake.calls(), calls);
}

#[test]
fn moves_that_are_refused() {
    let hub = Hub::new();
    let nobodys = Repo::new(&hub.c, "nobodys", &[("a.txt", "a")]).dir;
    for root in [&nobodys, &hub.root] {
        hub.fake
            .put_in_project(CLAUDE, root, copy("wiki", "qa", true, &[LOCAL]));
    }
    hub.put(copy("jira", "elsewhere", true, &[LOCAL]));
    // The account's own can be moved, but not as the project's.
    hub.fake.put(CLAUDE, own("jira", Some("qa"), "1.0.0", true));
    offer_what_cannot(&hub.c, &hub.cookie);
    let more = marketplaces(&hub.c)[1]["id"].clone();
    for (name, ..) in CANNOT {
        hub.put(copy(name, "more", true, &[LOCAL]));
    }
    let with = |plugin: &str, field: &str, value: Value| {
        let mut body = hub.body(plugin, &hub.root);
        body[field] = value;
        body
    };
    let (claude, codex) = (&hub.ids[0], &hub.ids[1]);
    let mut refused = vec![
        (with("wiki", "project", json!(1)), 400, "BAD_REQUEST"),
        (with("wiki", "project", Value::Null), 400, "BAD_REQUEST"),
        (with("wiki", "agents", json!([])), 400, "BAD_REQUEST"),
        (
            with("wiki", "agents", json!([claude, codex])),
            400,
            "BAD_REQUEST",
        ),
        (hub.body("wiki", &nobodys), 404, "NOT_FOUND"),
        (with("wiki", "project", json!(hub.root)), 404, "NOT_FOUND"),
        (with("wiki", "marketplace", json!("x")), 404, "NOT_FOUND"),
        (hub.body("none", &hub.root), 404, "NOT_FOUND"),
        (hub.body("jira", &hub.root), 409, "NOTHING_TO_MOVE"),
        (
            with("wiki", "agents", json!([codex])),
            409,
            "NOTHING_TO_MOVE",
        ),
        (with("wiki", "agents", json!(["x"])), 409, "NOTHING_TO_MOVE"),
    ];
    for (name, ..) in CANNOT {
        let body = with(name, "marketplace", more.clone());
        refused.push((body, 409, "NOTHING_TO_MOVE"));
    }
    let untouched = files_under(&hub.root);
    let refuses = |refused: &[(Value, u16, &str)]| {
        for (body, status, code) in refused {
            let r = hub.post(body);
            assert_eq!((r.status, r.code().as_str()), (*status, *code), "{body}");
        }
    };
    refuses(&refused);
    write(&hub.root, TEAM, "{}");
    sh(&hub.root, &["add", TEAM]);
    hub.fake.clear_project(CLAUDE, &hub.root);
    hub.put(copy("wiki", "qa", true, &[LOCAL, TEAM]));
    refuses(&[(hub.body("wiki", &hub.root), 409, "NOTHING_TO_MOVE")]);
    fs::remove_file(hub.root.join(TEAM)).unwrap();

    // The Hub's is on its way out.
    let skill = [("skills/a/SKILL.md", SKILL)];
    put_in_store(&hub.c, &hub.market, "wiki", &skill);
    let mark = "INSERT INTO plugin_removals (plugin) VALUES ('wiki')";
    hub.c.db().execute(mark, []).unwrap();
    refuses(&[(hub.body("wiki", &hub.root), 409, "PLUGIN_REMOVING")]);

    assert!(jobs(&hub.c, &hub.cookie).is_empty());
    let calls = hub.fake.calls();
    let changes = calls.iter().filter(|call| !call.contains(" list"));
    assert_eq!(changes.count(), 0, "{calls:?}");
    // Git's own index has changed.
    let is_ours = |file: &&PathBuf| !file.starts_with(hub.root.join(".git"));
    let now = files_under(&hub.root);
    assert_eq!(
        now.iter().filter(is_ours).collect::<Vec<_>>(),
        untouched.iter().filter(is_ours).collect::<Vec<_>>()
    );
    let count =
        "SELECT (SELECT count(*) FROM project_switches) + (SELECT count(*) FROM plugin_pending)";
    let rows: i64 = hub.c.db().query_row(count, [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn a_job_says_its_project() {
    let hub = Hub::new();
    // Another job: nothing in it is about a project.
    let nowhere = json!({ "url": file_url(&hub.c.dir.path().join("none")) }).to_string();
    let r = browser(&hub.c, &hub.cookie, "POST", MARKETPLACES, Some(&nowhere));
    let failed = ended(&hub.c, &hub.cookie, &started(&r)).unwrap();
    assert_eq!(failed["project"], Value::Null);
}
