//! A project's plugins in the agents' own files there (PRD-64). The projects are real Git
//! repositories in the test's folder; the agents' plugins are in memory (`common::plugins`), but
//! what is written to a project is written as the real adapters do. No real CLI and no real account
//! is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::live::{calls, live, script_path, send, wait_until, write_script};
use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, NotedGit, Repo, SKILL, add, agent, core_with_agents_and, default_dir,
    ended, events, refresh, sent, sh, started,
};
use common::{TestCore, files_under, sign_in};
use hub_platform::dir_key;
use serde_json::{Value, json};

/// A core whose sessions run on the script driver, with an agent of each of `kinds` signed in.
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

/// Has every kind of agent look signed in with the folder `dir`.
fn sign_in_to(dir: &Path) {
    let token = "antigravity-cli/antigravity-oauth-token";
    for file in [".credentials.json", "auth.json", token] {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), "").unwrap();
    }
}

fn start(c: &TestCore, agent: &str, cwd: &Path) -> String {
    // An agent's sessions have different ids.
    let id = format!("aaaaaaaa-0000-4000-8000-{:012}", calls(c).len() + 1);
    write_script(c, live(json!({ "agentSessionId": id }), json!({})));
    let body = json!({ "agentId": agent, "cwd": cwd, "text": "" }).to_string();
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn end(c: &TestCore, id: &str) {
    let r = send(c, "POST", &format!("/api/sessions/{id}/end"), Some("{}"));
    assert!(r.status < 300, "{}", r.body);
    wait_until("the session to end", || {
        let sessions = common::live::list(c);
        let session = sessions.iter().find(|session| session["id"] == id);
        session.unwrap()["state"] == "ended"
    });
}

/// Takes a session that has ended off the list.
fn forget(c: &TestCore, id: &str) {
    let r = send(c, "DELETE", &format!("/api/sessions/{id}"), None);
    assert!(r.status < 300, "{}", r.body);
}

fn new_dir(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.dir.path().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_repo(c: &TestCore, name: &str) -> PathBuf {
    let dir = Repo::new(c, name, &[("a.txt", "a")]).dir;
    // Whatever this machine's user has Git ignore.
    sh(&dir, &["config", "core.excludesFile", "none"]);
    dir
}

/// The key of the project at `root`.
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

/// Waits until the projects with sessions are those at `roots`, in this order.
fn wait_for_projects(c: &TestCore, cookie: &str, roots: &[&Path]) {
    let expected: Vec<Value> = roots.iter().map(|root| json!(root)).collect();
    wait_until("the projects", || {
        let shown = projects(c, cookie);
        let shown = shown.iter().map(|project| project["root"].clone());
        shown.collect::<Vec<Value>>() == expected
    });
}

#[test]
fn the_projects_are_those_with_conversations() {
    let mut git = None;
    let (c, cookie, _, ids) = core(&["claude", "codex"], |c| {
        let noted = NotedGit::new(c);
        // The folders of the sessions are looked at with it too.
        c.git = Some(noted.path.clone());
        git = Some(noted);
    });
    let git = git.unwrap();
    assert_eq!(projects(&c, &cookie), [Value::Null; 0]);

    let repo = new_repo(&c, "Beta");
    let linked = new_dir(&c, "trees").join("linked");
    let add = ["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "x"];
    sh(&repo, &add);
    let plain = new_dir(&c, "alpha");
    let mut socket = events(&c);
    let in_worktree = start(&c, &ids[0], &linked);
    wait_for_projects(&c, &cookie, &[&repo]);
    let was_told = sent(&c, &mut socket)
        .iter()
        .any(|event| event["type"] == "plugins.changed" && event["data"] == json!({"done": true}));
    assert!(was_told);
    let in_repo = start(&c, &ids[1], &repo);
    let in_plain = start(&c, &ids[0], &plain);
    wait_for_projects(&c, &cookie, &[&plain, &repo]);

    let set = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES (?1, ?2, ?3, ?4)";
    c.db()
        .execute(set, ("codex", key(&repo), "jira", false))
        .unwrap();
    let runs = git.runs().len();
    let shown = projects(&c, &cookie);
    assert_eq!(git.runs().len(), runs);
    assert_eq!(
        shown[0],
        json!({ "key": key(&plain), "name": "alpha", "root": plain, "set": {}, "problems": {} })
    );
    assert_eq!(shown[1]["key"], key(&repo));
    assert_eq!(shown[1]["name"], "Beta");
    assert_eq!(shown[1]["set"], json!({ "codex": { "jira": false } }));

    // One that ended still counts; the last one that goes takes the project along.
    for id in [&in_repo, &in_worktree, &in_plain] {
        end(&c, id);
    }
    forget(&c, &in_worktree);
    forget(&c, &in_plain);
    wait_for_projects(&c, &cookie, &[&repo]);
    forget(&c, &in_repo);
    wait_for_projects(&c, &cookie, &[]);
}

const CLAUDE: &str = ".claude/settings.local.json";
const CODEX: &str = ".codex/config.toml";
const NAMES: &str = ".agents/plugins.json";
const COPY: &str = ".agents/plugins/jira/skills/a/SKILL.md";
const KINDS: [&str; 3] = ["claude", "codex", "agy"];

/// A core that looks often, with an agent of each of [`KINDS`], and `jira` and `wiki` installed.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    repo: Repo,
    /// The id of the marketplace.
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
            fake,
            ids,
            repo,
            market,
        };
        hub.install("jira");
        hub.install("wiki");
        hub
    }

    fn install(&self, plugin: &str) {
        let body = json!({ "marketplace": self.market, "plugin": plugin }).to_string();
        let r = browser(&self.c, &self.cookie, "POST", INSTALLED, Some(&body));
        // Taking back that it is to be removed is no install.
        assert_eq!(ended(&self.c, &self.cookie, &started(&r)), None);
    }

    fn uninstall(&self, plugin: &str) -> Option<Value> {
        let path = format!("{INSTALLED}/{plugin}");
        let r = browser(&self.c, &self.cookie, "DELETE", &path, None);
        ended(&self.c, &self.cookie, &started(&r))
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    /// Writes down what is set in the project at `root`; no file is written for it yet.
    fn set(&self, kind: &str, root: &Path, plugin: &str, on: bool) {
        let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                   VALUES (?1, ?2, ?3, ?4)
                   ON CONFLICT DO UPDATE SET is_on = excluded.is_on";
        let row = (kind, key(root), plugin, on);
        self.c.db().execute(sql, row).unwrap();
    }

    /// Has `jira` off in every kind of agent in the project at `root`.
    fn all_off(&self, root: &Path) {
        for kind in KINDS {
            self.set(kind, root, "jira", false);
        }
    }

    /// `jira` as the agents get it, in the three files.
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

    /// Whether every kind of agent has `jira` off in the project at `root`, and nothing else.
    fn is_all_off(&self, root: &Path) -> bool {
        let mut files = self.off_files().into_iter();
        files.all(|(file, text)| read(root, file).as_ref() == Some(&text))
    }

    /// `kind project` of every place the Hub left something in.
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

    /// Waits until every project was looked at from now on: `other` is one, where `jira` is off
    /// for Claude Code.
    fn wait_for_a_look(&self, other: &Path) {
        // The second look began after this did.
        for _ in 0..2 {
            fs::remove_file(other.join(CLAUDE)).unwrap();
            wait_until("a look", || other.join(CLAUDE).exists());
        }
    }

    /// A project with a session, where `jira` is off for Claude Code.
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

/// Every file under `dir`, but for Git's own.
fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let files = files_under(dir).into_iter();
    let files = files.filter(|file| !file.components().any(|part| part.as_os_str() == ".git"));
    files
        .map(|file| (file.clone(), fs::read(&file).unwrap()))
        .collect()
}

fn status(root: &Path) -> String {
    sh(root, &["status", "--porcelain"])
}

fn hidden(root: &Path) -> Vec<String> {
    let text = read(root, ".git/info/exclude").unwrap_or_default();
    let lines = text.lines().filter(|line| line.starts_with('/'));
    lines.map(str::to_string).collect()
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
    // Nobody trusts the folder in Codex.
    hub.wait_for_problems(&repo, &json!({ "codex": ["untrusted"] }));

    // A start puts right what changed while the core was not there.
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
fn a_change_in_the_project_is_put_back() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    hub.all_off(&repo);
    start(&hub.c, &hub.ids[0], &repo);
    wait_until("the files", || hub.is_all_off(&repo));
    let on = hub.off_files()[0].1.replace("false", "true");
    fs::write(repo.join(CLAUDE), on).unwrap();
    fs::write(repo.join(CODEX), "").unwrap();
    fs::remove_file(repo.join(NAMES)).unwrap();
    wait_until("it to be put back", || hub.is_all_off(&repo));

    // One that is on is what the store has now.
    hub.set("agy", &repo, "jira", true);
    wait_until("the copy", || read(&repo, COPY).as_deref() == Some(SKILL));
    let newer = SKILL.replace("Do it.", "Do it well.");
    hub.repo.commit(&[("jira/skills/a/SKILL.md", &newer)]);
    let (c, cookie) = (&hub.c, &hub.cookie);
    let job = started(&refresh(c, cookie, &hub.market));
    assert_eq!(ended(c, cookie, &job), None);
    let path = format!("{INSTALLED}/jira/update");
    let job = started(&browser(c, cookie, "POST", &path, Some("{}")));
    assert_eq!(ended(c, cookie, &job), None);
    wait_until("the newer copy", || {
        read(&repo, COPY) == Some(newer.clone())
    });
    assert!(!repo.join(NAMES).exists());
}

#[test]
fn git_sees_nothing_new() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    let own = "{\n  \"model\": \"opus\"\n}\n";
    common::plugins::write(&repo, CLAUDE, own);
    common::plugins::write(&repo, ".gitignore", ".codex/\n");
    let before = (status(&repo), hidden(&repo));
    hub.all_off(&repo);
    hub.set("agy", &repo, "wiki", true);
    start(&hub.c, &hub.ids[0], &repo);
    wait_until("the files", || hub.left().len() == 3);
    wait_until("the last file", || repo.join(NAMES).exists());
    assert_eq!(status(&repo), before.0);
    // Neither the user's own file nor what is ignored already.
    let lines = ["/.agents/plugins.json", "/.agents/plugins/wiki/"];
    let mut now = hidden(&repo);
    now.sort();
    assert_eq!(now, lines);
    assert_eq!(read(&repo, ".gitignore").unwrap(), ".codex/\n");

    hub.c
        .db()
        .execute("DELETE FROM project_switches", [])
        .unwrap();
    wait_until("nothing to be left", || hub.left().is_empty());
    assert_eq!((status(&repo), hidden(&repo)), before);
    assert_eq!(read(&repo, CLAUDE).unwrap(), own);
}

#[test]
fn a_tracked_file_is_left_alone() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    // One of them says what is set already.
    let codex = &hub.off_files()[1].1;
    for (file, text) in [(CLAUDE, "{}"), (CODEX, codex.as_str()), (NAMES, "{}")] {
        common::plugins::write(&repo, file, text);
    }
    sh(&repo, &["add", "--force", "."]);
    let before = contents(&repo);
    hub.all_off(&repo);
    start(&hub.c, &hub.ids[0], &repo);
    let tracked = json!({ "claude": ["tracked"], "agy": ["tracked"], "codex": ["untrusted"] });
    hub.wait_for_problems(&repo, &tracked);
    assert_eq!(contents(&repo), before);
    assert!(hidden(&repo).is_empty());
}

/// A link at `at` to the folder `target`: on Windows a junction, which needs no right.
fn link(target: &Path, at: &Path) {
    #[cfg(windows)]
    {
        let mut make = std::process::Command::new("cmd");
        let paths = [at, target].map(|path| path.to_str().unwrap().replace('/', "\\"));
        let made = make.args(["/d", "/c", "mklink", "/J"]).args(paths).output();
        assert!(made.unwrap().status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
}

#[test]
fn a_link_is_not_followed() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    let outside = new_dir(&hub.c, "outside");
    for file in [
        "settings.local.json",
        "config.toml",
        "plugins.json",
        "plugins/jira/x",
    ] {
        common::plugins::write(&outside, file, "{}");
    }
    for folder in [".claude", ".codex", ".agents"] {
        link(&outside, &repo.join(folder));
    }
    let before = contents(&outside);
    hub.all_off(&repo);
    hub.set("agy", &repo, "wiki", true);
    start(&hub.c, &hub.ids[0], &repo);
    let links = json!({ "claude": ["link"], "codex": ["link", "untrusted"], "agy": ["link"] });
    hub.wait_for_problems(&repo, &links);
    assert_eq!(contents(&outside), before);
}

#[test]
fn writes_only_in_listed_projects() {
    let hub = Hub::new();
    let unlisted = new_repo(&hub.c, "unlisted");
    let folder = new_dir(&hub.c, "folder");
    let before = contents(hub.c.dir.path().join("repos").as_path());
    hub.all_off(&unlisted);
    hub.all_off(&folder);
    // A path is no key.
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

#[test]
fn an_accounts_own_folder_is_no_project() {
    let hub = Hub::new();
    let home = hub.c.home();
    let account = home.join(".claude-other");
    sign_in_to(&account);
    agent(&hub.c, "claude", "D", Some(&account));
    let folders = [".claude", ".codex", ".claude-other"].map(|name| home.join(name));
    let look = || folders.each_ref().map(|folder| contents(folder));
    let before = look();
    for root in [&home, &account] {
        hub.set("claude", root, "jira", false);
        hub.set("codex", root, "jira", false);
        start(&hub.c, &hub.ids[0], root);
        let both =
            json!({ "claude": ["account_folder"], "codex": ["account_folder", "untrusted"] });
        hub.wait_for_problems(root, &both);
    }
    assert_eq!(look(), before);
    assert!(hub.left().is_empty());
}

#[test]
fn one_out_of_the_list_is_left() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    hub.all_off(&repo);
    let session = start(&hub.c, &hub.ids[0], &repo);
    wait_until("the files", || {
        hub.is_all_off(&repo) && hub.left().len() == 3
    });
    let other = hub.other();
    end(&hub.c, &session);
    forget(&hub.c, &session);
    wait_for_projects(&hub.c, &hub.cookie, &[&other]);
    let on = hub.off_files()[0].1.replace("false", "true");
    fs::write(repo.join(CLAUDE), &on).unwrap();
    hub.wait_for_a_look(&other);
    assert_eq!(read(&repo, CLAUDE).unwrap(), on);
    assert!(repo.join(CODEX).exists() && repo.join(NAMES).exists());
    assert_eq!(hub.left().len(), 4);

    start(&hub.c, &hub.ids[0], &repo);
    wait_until("it to be put back", || hub.is_all_off(&repo));
}

#[test]
fn removing_a_plugin_cleans_every_project() {
    let hub = Hub::new();
    let [listed, unlisted, gone] = ["listed", "unlisted", "gone"].map(|n| new_repo(&hub.c, n));
    let before = contents(&unlisted);
    let mut sessions = Vec::new();
    for root in [&listed, &unlisted, &gone] {
        hub.all_off(root);
        sessions.push(start(&hub.c, &hub.ids[0], root));
    }
    let all = [&listed, &unlisted, &gone];
    wait_until("the files", || {
        all.iter().all(|root| hub.is_all_off(root)) && hub.left().len() == 9
    });
    for session in &sessions[1..] {
        end(&hub.c, session);
        forget(&hub.c, session);
    }
    wait_for_projects(&hub.c, &hub.cookie, &[&listed]);

    // It cannot be removed from one agent: it is as good as gone.
    hub.fake.fail("codex", "remove", "codex said no");
    assert!(hub.uninstall("jira").is_some());
    let is_clean = |root: &Path| contents(root) == before.clone();
    wait_until("the project to be clean", || {
        [CLAUDE, CODEX, NAMES]
            .iter()
            .all(|file| !listed.join(file).exists())
    });
    let sql = "SELECT count(*) FROM project_switches";
    let count = || -> i64 { hub.c.db().query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(count(), 9);
    // The user keeps it.
    hub.install("jira");
    wait_until("the files again", || hub.is_all_off(&listed));

    // For good, and where one folder is not there any more.
    wait_until("the folder to be free", || {
        fs::remove_dir_all(&gone).is_ok()
    });
    hub.fake.mend("codex", "remove");
    assert_eq!(hub.uninstall("jira"), None);
    wait_until("nothing to be left", || hub.left().is_empty());
    assert!(is_clean(&unlisted));
    assert_eq!(status(&unlisted), "");
    assert!(hidden(&unlisted).is_empty());
    assert!(!listed.join(CLAUDE).exists());
    assert!(!gone.exists());
    assert_eq!(count(), 0);
}

#[test]
fn the_last_agent_of_a_kind() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    hub.all_off(&repo);
    start(&hub.c, &hub.ids[0], &repo);
    wait_until("the files", || {
        hub.is_all_off(&repo) && hub.left().len() == 3
    });
    let account = new_dir(&hub.c, "home/.codex-other");
    let second = agent(&hub.c, "codex", "D", Some(&account));
    let remove = |id: &str| {
        let r = send(&hub.c, "DELETE", &format!("/api/agents/{id}"), None);
        assert_eq!(r.status, 204, "{}", r.body);
    };
    let kinds = || -> Vec<String> {
        let db = hub.c.db();
        let sql = "SELECT kind FROM project_switches ORDER BY 1";
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    remove(&hub.ids[1]);
    let other = hub.other();
    hub.wait_for_a_look(&other);
    assert!(repo.join(CODEX).exists());
    remove(&second);
    wait_until("its file to go", || {
        !repo.join(".codex").exists() && hub.left().len() == 3
    });
    assert_eq!(kinds(), ["agy", "claude", "claude"]);
    assert!(repo.join(CLAUDE).exists() && repo.join(NAMES).exists());
}

#[test]
fn what_cannot_be_cleaned_waits() {
    let hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    hub.set("claude", &repo, "jira", false);
    let session = start(&hub.c, &hub.ids[0], &repo);
    let place = ("claude".to_string(), key(&repo));
    wait_until("the file", || hub.left() == [place.clone()]);
    let other = hub.other();
    end(&hub.c, &session);
    forget(&hub.c, &session);
    wait_for_projects(&hub.c, &hub.cookie, &[&other]);
    sh(&repo, &["add", "--force", CLAUDE]);
    let text = read(&repo, CLAUDE);
    assert_eq!(hub.uninstall("jira"), None);
    wait_until("the other to be clean", || !other.join(CLAUDE).exists());
    wait_until("only one to be left", || hub.left() == [place.clone()]);
    assert_eq!(read(&repo, CLAUDE), text);

    sh(&repo, &["rm", "--quiet", "--cached", CLAUDE]);
    wait_until("nothing to be left", || hub.left().is_empty());
    assert!(!repo.join(".claude").exists());
    assert_eq!(status(&repo), "");
}

#[test]
fn a_stop_while_writing() {
    let mut hub = Hub::new();
    let repo = new_repo(&hub.c, "one");
    hub.set("agy", &repo, "jira", false);
    hub.fake
        .fail_times("agy", "write_project", "the core stops", 1);
    start(&hub.c, &hub.ids[2], &repo);
    wait_until("the file", || repo.join(NAMES).exists());
    hub.c.stop();
    let row: String = hub
        .c
        .db()
        .query_row("SELECT written FROM project_files", [], |r| r.get(0))
        .unwrap();
    let row: Value = serde_json::from_str(&row).unwrap();
    assert_eq!(row["excluded"], json!(["jira"]));
    assert_eq!(row["hidden"], json!(["/.agents/plugins.json"]));

    // It is still known to be the Hub's.
    hub.c
        .db()
        .execute("DELETE FROM project_switches", [])
        .unwrap();
    hub.restart();
    wait_until("nothing to be left", || hub.left().is_empty());
    assert!(!repo.join(".agents").exists());
    assert!(hidden(&repo).is_empty());
}
