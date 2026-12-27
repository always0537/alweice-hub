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
    CANNOT, FakePlugins, LIST, MARKETPLACES, NotedGit, Repo, SKILL, add, as_git_says, assert_error,
    core_with_agents_and, default_dir, ended, file_url, found, install as put_in_store, jobs, link,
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

/// A repository, by the path the core goes by.
fn new_repo(c: &TestCore, name: &str) -> PathBuf {
    let dir = Repo::new(c, name, &[("a.txt", "a")]).dir;
    as_git_says(&dir, "--show-toplevel")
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
    let nobodys = new_repo(&hub.c, "nobodys");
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
    let nobodys = new_repo(&hub.c, "nobodys");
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

/// What the user has in the project's file, beside what is said of plugins.
const MINE: &str = r#"{"model":"opus","enabledPlugins":{"jira@qa":true}}"#;

impl Hub {
    /// With a `jira` of the user's own in the project, on or off, and a second project that has it
    /// too.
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

    /// Asks for `jira` to be moved in the project; the job.
    fn start(&self) -> String {
        started(&self.post(&self.body("jira", &self.root)))
    }

    fn ended(&self, job: &str) -> Option<Value> {
        ended(&self.c, &self.cookie, job)
    }

    /// Each failure of a job in an agent: its place in [`KINDS`], and why.
    fn failures(&self, failed: &Value) -> Vec<(usize, String)> {
        assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
        let failures = failed["failures"].as_array().unwrap().iter();
        let failure = |failure: &Value| {
            let agent = self
                .ids
                .iter()
                .position(|id| failure["agent"] == id.as_str());
            let why = failure["message"].as_str().unwrap().to_string();
            (agent.unwrap(), why)
        };
        failures.map(failure).collect()
    }

    /// Why the job, which failed in Claude Code alone, did.
    fn why(&self, job: &str) -> String {
        let failed = self.ended(job).expect("it to fail");
        let mut failures = self.failures(&failed);
        assert_eq!(failures.len(), 1, "{failed}");
        assert_eq!(failures[0].0, 0);
        failures.remove(0).1
    }

    /// The first column of what `sql` finds, as text.
    fn rows(&self, sql: &str) -> Vec<String> {
        let db = self.c.db();
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// `kind project plugin is_on` of everything set for a project.
    fn set(&self) -> Vec<String> {
        self.rows(
            "SELECT kind || ' ' || project_key || ' ' || plugin || ' ' || is_on
             FROM project_switches ORDER BY 1",
        )
    }

    /// Whether `jira` is set to be on in each agent, in the order of [`KINDS`]; `-` when nothing
    /// is set.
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

    /// Whether the project's file says that the Hub's `jira` is on; `None` when it says nothing.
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

    /// The user has one in the project that works: their own, or the Hub's.
    fn assert_one(&self, when: &str) {
        let has_ours = self.fake.ours(CLAUDE, "jira").is_some() && self.in_file() == Some(true);
        assert!(self.has_own() || has_ours, "{when}");
    }

    /// The Hub's `jira` is in the place of the user's own in the project, and off everywhere else.
    fn assert_moved(&self, other: &Path, when: &str) {
        assert!(!self.has_own(), "{when}");
        assert_eq!(self.set(), [self.jira_on()], "{when}");
        assert_eq!(self.in_file(), Some(true), "{when}");
        let has = KINDS.map(|kind| self.fake.ours(kind, "jira"));
        // Off is not installed in the last one.
        assert_eq!(has, [Some(false), Some(false), None], "{when}");
        assert_eq!(self.settings(), ["0", "0", "0"], "{when}");
        assert_eq!(self.pending(), [""; 0], "{when}");
        assert_eq!(self.fake.in_project(CLAUDE, other).len(), 1, "{when}");
        assert!(!other.join(".claude").exists(), "{when}");
    }
}

#[test]
fn a_job_says_its_project() {
    let (hub, other) = Hub::with_own(true);
    // Another job: nothing in it is about a project.
    let nowhere = json!({ "url": file_url(&hub.c.dir.path().join("none")) }).to_string();
    let r = browser(&hub.c, &hub.cookie, "POST", MARKETPLACES, Some(&nowhere));
    let failed = hub.ended(&started(&r)).unwrap();
    assert_eq!(failed["project"], Value::Null);

    let held = hub.fake.hold(CLAUDE, "install_copy");
    let id = hub.start();
    wait_until("the job", || hub.fake.has_waited(CLAUDE, "install_copy"));
    assert_eq!(hub.start(), id);
    // Another project is another job, and so is the account.
    let of_other = started(&hub.post(&hub.body("jira", &other)));
    assert_ne!(of_other, id);
    let mut everywhere = hub.body("jira", &hub.root);
    everywhere.as_object_mut().unwrap().remove("project");
    hub.fake.put(CLAUDE, own("jira", Some("qa"), "1.0.0", true));
    let of_account = started(&hub.post(&everywhere));
    let expected = [
        (&id, json!(key(&hub.root))),
        (&of_other, json!(key(&other))),
        (&of_account, Value::Null),
    ];
    let listed = hub.get(LIST).json()["jobs"].clone();
    for (job, project) in &expected {
        let mut listed = listed.as_array().unwrap().iter();
        let shown = listed.find(|shown| shown["id"] == job.as_str()).unwrap();
        assert_eq!(shown["project"], *project);
    }
    hub.fake.fail(CLAUDE, "install_copy", "claude said no");
    held.add_permits(99);
    let failed = hub.ended(&of_other).unwrap();
    assert_eq!(failed["kind"], "move");
    assert_eq!(failed["project"], json!(key(&other)));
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
    // The user's own goes last.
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

#[test]
fn one_that_is_off_stays_off() {
    let (hub, _) = Hub::with_own(false);
    assert_eq!(hub.ended(&hub.start()), None);
    assert!(!hub.has_own());
    assert_eq!(hub.set(), [""; 0]);
    assert_eq!(fs::read_to_string(hub.root.join(LOCAL)).unwrap(), MINE);
    assert_eq!(hub.fake.ours(CLAUDE, "jira"), Some(false));
    assert_eq!(hub.settings(), ["0", "0", "0"]);
}

#[test]
fn one_the_hub_has_already() {
    // On in Codex, and in Claude Code: missing, though it is set, or as it is set.
    for claude in [None, Some(false), Some(true)] {
        let (hub, other) = Hub::with_own(true);
        let skill = [("skills/a/SKILL.md", SKILL)];
        put_in_store(&hub.c, &hub.market, "jira", &skill);
        let packed =
            hub_agent::plugins::Marker::read(&common::plugins::store(&hub.c).join("plugins/jira"));
        let ours = |on: bool| Found {
            packed: packed.clone(),
            ..found("jira", true, on)
        };
        hub.fake.put("codex", ours(true));
        if let Some(on) = claude {
            hub.fake.put(CLAUDE, ours(on));
        }
        let set = "INSERT INTO plugin_settings (agent_id, plugin, is_on) VALUES (?1, 'jira', ?2)";
        let on = claude.unwrap_or(true);
        for (id, on) in [(&hub.ids[0], on), (&hub.ids[1], true)] {
            hub.c.db().execute(set, (id, on)).unwrap();
        }
        // Another project's setting is none of its business.
        let elsewhere = format!("codex {} jira 0", key(&other));
        let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                   VALUES ('codex', ?1, 'jira', 0)";
        hub.c.db().execute(sql, [key(&other)]).unwrap();
        let settings = hub.settings();
        let before = hub.fake.calls().len();
        assert_eq!(hub.ended(&hub.start()), None);
        assert!(!hub.has_own());
        assert_eq!(hub.in_file(), Some(true));
        assert_eq!(hub.set(), [hub.jira_on(), elsewhere]);
        assert_eq!(hub.settings()[..2], settings[..2]);
        assert_eq!(hub.fake.ours(CLAUDE, "jira"), Some(on));
        assert_eq!(hub.fake.ours("codex", "jira"), Some(true));
        let calls = hub.fake.calls().split_off(before);
        let installs = calls.iter().filter(|call| call.contains("install_copy"));
        assert_eq!(installs.count(), usize::from(claude.is_none()), "{calls:?}");
    }
}

#[test]
fn a_project_that_cannot_be_written() {
    let (hub, _) = Hub::with_own(true);
    hub.fake.fail(CLAUDE, "busy", "");
    let why = hub.why(&hub.start());
    assert_eq!(
        why,
        "This project's settings file keeps changing. Try again."
    );
    assert!(hub.has_own());
    assert_eq!(hub.set(), [""; 0]);
    assert_eq!(hub.in_file(), None);

    // What was set before is again.
    let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES ('claude', ?1, 'jira', 0)";
    hub.c.db().execute(sql, [key(&hub.root)]).unwrap();
    hub.why(&hub.start());
    assert_eq!(hub.set(), [format!("claude {} jira 0", key(&hub.root))]);
    assert!(hub.has_own());
    hub.fake.mend(CLAUDE, "busy");

    // It changed while the job waited, before anything is set.
    let held = hub.fake.hold(CLAUDE, "list_project");
    let started = std::thread::scope(|s| {
        let asked = s.spawn(|| hub.start());
        wait_until("the request", || {
            hub.fake.has_waited(CLAUDE, "list_project")
        });
        held.add_permits(1);
        asked.join().unwrap()
    });
    sh(&hub.root, &["add", "-f", LOCAL]);
    held.add_permits(9);
    let why = hub.why(&started);
    assert_eq!(why, "This project's settings file is shared in Git.");
    assert!(hub.has_own());
    let calls = hub.fake.calls();
    let is_removal = |call: &String| call.contains("remove");
    assert!(!calls.iter().any(is_removal), "{calls:?}");
}

/// Where a move can be cut off: after it is in the store, after it is installed in Claude Code, on
/// and off, after the file is written and before the user's own is removed, and after that.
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

#[test]
fn goes_on_after_a_failure() {
    let steps = [
        "install_copy",
        "set_on",
        "remove_project",
        "remove_project done",
    ];
    std::thread::scope(|s| {
        for method in steps {
            s.spawn(move || {
                let (hub, other) = Hub::with_own(true);
                hub.fake.fail(CLAUDE, method, "claude said no");
                assert_eq!(hub.why(&hub.start()), "claude said no", "{method}");
                hub.assert_one(method);
                // The others have it all the same.
                assert_eq!(hub.fake.ours("codex", "jira"), Some(false), "{method}");
                hub.fake.mend(CLAUDE, method);
                press_again(&hub, method);
                hub.assert_moved(&other, method);
            });
        }
    });
}

/// Moves what is still to be moved.
fn press_again(hub: &Hub, when: &str) {
    let r = hub.post(&hub.body("jira", &hub.root));
    if hub.has_own() {
        assert_eq!(hub.ended(&started(&r)), None, "{when}");
    } else {
        assert_error(&r, 409, "NOTHING_TO_MOVE");
    }
}

#[test]
fn one_that_is_switched_meanwhile() {
    for was_on in [false, true] {
        let (hub, _) = Hub::with_own(was_on);
        let held = hub.fake.hold(CLAUDE, "install_copy");
        let id = hub.start();
        wait_until("the job", || hub.fake.has_waited(CLAUDE, "install_copy"));
        hub.fake.clear_project(CLAUDE, &hub.root);
        hub.put(copy("jira", "qa", !was_on, &[LOCAL]));
        held.add_permits(9);
        let why = "Your own copy was turned on or off meanwhile. Try again.";
        assert_eq!(hub.why(&id), why);
        assert!(hub.has_own());
        assert_eq!(hub.set(), [""; 0]);
        assert_eq!(hub.in_file(), None);

        // It goes by how it is now.
        press_again(&hub, "switched");
        assert!(!hub.has_own());
        assert_eq!(hub.in_file(), (!was_on).then_some(true));
    }
}

/// Outside Git, a link to a folder is a project of its own, and only one of the two writes there.
#[test]
fn a_folder_another_project_writes_to() {
    let mut hub = Hub::new();
    let folder = hub.c.dir.path().join("folder");
    let way = hub.c.dir.path().join("way");
    fs::create_dir(&folder).unwrap();
    link(&folder, &way);
    hub.work_in(&[&folder, &way]);
    hub.root = way.clone();
    write(&way, LOCAL, MINE);
    hub.put(copy("jira", "qa", true, &[LOCAL]));
    assert_eq!(hub.blocked(), ["jira: move"]);

    // The other one gets to be the one that writes while the job installs.
    let held = hub.fake.hold(CLAUDE, "install_copy");
    let id = hub.start();
    wait_until("the job", || hub.fake.has_waited(CLAUDE, "install_copy"));
    let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES ('claude', ?1, 'jira', 0)";
    hub.c.db().execute(sql, [key(&folder)]).unwrap();
    held.add_permits(9);
    let why = "This project's settings can't be written; see logs/core.log.";
    assert_eq!(hub.why(&id), why);
    assert!(hub.has_own());
    let of_folder = format!("{CLAUDE} {} jira 0", key(&folder));
    assert_eq!(hub.set(), [of_folder]);
    wait_until("the other's setting", || hub.in_file() == Some(false));
    assert_eq!(hub.blocked(), ["jira: failed"]);
    let r = hub.post(&hub.body("jira", &way));
    assert_error(&r, 409, "NOTHING_TO_MOVE");
    assert!(hub.has_own());

    // Once nothing is set there, this one writes.
    let path = "/api/plugins/project";
    let unset = json!({ "project": key(&folder), "kind": CLAUDE, "plugin": "jira", "on": null });
    let r = browser(&hub.c, &hub.cookie, "PUT", path, Some(&unset.to_string()));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(hub.in_file(), None);
    assert_eq!(hub.ended(&hub.start()), None);
    assert!(!hub.has_own());
    assert_eq!(hub.set(), [hub.jira_on()]);
    assert_eq!(hub.in_file(), Some(true));
}

#[test]
fn another_agent_that_fails() {
    let (hub, _) = Hub::with_own(true);
    hub.fake.fail("codex", "install_copy", "codex said no");
    let failed = hub.ended(&hub.start()).unwrap();
    assert_eq!(hub.failures(&failed), [(1, "codex said no".to_string())]);
    assert_eq!(failed["project"], json!(key(&hub.root)));
    assert!(!hub.has_own());
    assert_eq!(hub.in_file(), Some(true));
    assert_eq!(hub.set(), [hub.jira_on()]);
    assert_eq!(hub.pending(), [format!("{} codex said no", hub.ids[1])]);
}

#[test]
fn the_users_own_stays_when_the_hubs_is_removed() {
    for (kind, method) in &STEPS[..3] {
        let (hub, _) = Hub::with_own(true);
        let held = hub.fake.hold(kind, method);
        let id = hub.start();
        wait_until(method, || hub.fake.has_waited(kind, method));
        let path = "/api/plugins/installed/jira";
        let removal = started(&browser(&hub.c, &hub.cookie, "DELETE", path, None));
        held.add_permits(99);
        assert!(hub.ended(&id).is_some(), "{method}");
        assert_eq!(hub.ended(&removal), None, "{method}");
        assert!(hub.has_own(), "{method}");
        assert_eq!(hub.fake.ours(CLAUDE, "jira"), None, "{method}");
        assert_eq!(hub.set(), [""; 0], "{method}");
        assert_eq!(hub.in_file(), None, "{method}");
    }
}
