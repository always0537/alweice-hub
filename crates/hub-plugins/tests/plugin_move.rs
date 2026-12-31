#![cfg(feature = "testing")]

mod common;

use std::path::PathBuf;

use common::live::wait_until;
use common::machines::browser;
use common::plugins::{
    FakePlugins, Files, INSTALLED, Repo, SKILL, add, core_with_agents, ended,
    install as put_in_store, list, names_in, offering, outside, own, plugins_dir, read_files, row,
    some_files, started, store, versioned,
};
use common::{Resp, TestCore};
use hub_agent::plugins::{Found, Marker};
use serde_json::{Value, json};

const ONLY: &str = "agy";

struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    id: String,
}

impl Hub {
    fn new(kind: &str, on: bool) -> Hub {
        let (c, cookie, fake, ids) = core_with_agents(&[kind]);
        fake.have_one_per_name(kind);
        let files = [
            ("jira/skills/a/SKILL.md", "newer"),
            ("jira/.claude-plugin/plugin.json", &*versioned("3.0.0")),
        ];
        let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
        let market = add(&c, &cookie, &repo.url());
        let files = [
            ("skills/a/SKILL.md", SKILL),
            (".claude-plugin/plugin.json", &*versioned("2.0.0")),
        ];
        put_in_store(&c, &market, "jira", &files);
        fake.put(kind, own("jira", None, "1.0.0", on));
        Hub {
            c,
            cookie,
            fake,
            id: ids[0].clone(),
        }
    }

    fn put_row(&self, on: bool, had_ours: bool) {
        let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, 'jira', ?2, '', ?3, NULL)";
        let db = self.c.db();
        db.execute(sql, (&self.id, on, had_ours)).unwrap();
    }

    fn row(&self) -> Option<String> {
        let sql = "SELECT group_concat(is_on || ' ' || own || ' ' || had_ours) FROM plugin_pending";
        self.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn try_again(&self) -> String {
        let path = format!("{INSTALLED}/jira/agents/{}/settle", self.id);
        let r = browser(&self.c, &self.cookie, "POST", &path, Some("{}"));
        started(&r)
    }

    fn settle(&self) -> Option<String> {
        let failed = ended(&self.c, &self.cookie, &self.try_again())?;
        assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
        let failures = failed["failures"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{failed}");
        assert_eq!(failures[0]["agent"], self.id.as_str());
        Some(failures[0]["message"].as_str().unwrap().to_string())
    }

    fn has(&self) -> Vec<(bool, String, bool)> {
        let mut plugins = self.fake.plugins(ONLY);
        plugins.retain(|p| p.name == "jira");
        plugins.sort_by_key(|p| p.ours);
        let packed = Marker::read(&store(&self.c).join("plugins/jira"));
        for plugin in plugins.iter().filter(|p| p.ours) {
            assert_eq!(plugin.packed, packed);
        }
        let told = plugins.into_iter();
        told.map(|p| (p.ours, p.version.unwrap(), p.enabled))
            .collect()
    }

    fn changes(&self, before: usize) -> Vec<String> {
        let calls = self.fake.calls().split_off(before);
        let calls = calls.iter().filter_map(|call| {
            let call = call.strip_prefix(ONLY).unwrap().trim_start();
            (call != "list" && call != "convert jira").then(|| call.to_string())
        });
        calls.collect()
    }

    fn backup(&self) -> PathBuf {
        plugins_dir(&self.c, "backup").join(&self.id).join("jira")
    }

    fn assert_backup(&self, backed_up: Option<&Files>) {
        let names = names_in(self.backup().parent().unwrap());
        match backed_up {
            Some(files) => {
                assert_eq!(names, ["jira"]);
                assert_eq!(&read_files(&self.backup()), files);
            }
            None => assert!(names.is_empty(), "{names:?}"),
        }
    }

    fn pending(&self) -> Value {
        row(&list(&self.c, &self.cookie), "jira")["agents"][0]["pending"].clone()
    }
}

fn users(on: bool) -> (bool, String, bool) {
    (false, "1.0.0".into(), on)
}

fn broken_files() -> [Files; 2] {
    let (mut fewer, mut longer) = (some_files(), some_files());
    fewer.remove("skills/a/SKILL.md").unwrap();
    longer.insert("plugin.json".into(), "{ }".into());
    [fewer, longer]
}

#[test]
fn a_move_of_the_only_copy_that_fails() {
    let hub = Hub::new(ONLY, true);
    let has_own = |what: &str| {
        assert_eq!(hub.has(), [users(true)], "{what}");
        assert_eq!(hub.fake.files(ONLY, "jira"), some_files(), "{what}");
        assert_eq!(hub.row(), None, "{what}");
        hub.assert_backup(None);
    };
    hub.put_row(true, false);
    hub.fake.fail(ONLY, "back_up", "there is a link in it");
    let before = hub.fake.calls().len();
    assert_eq!(hub.settle().as_deref(), Some("there is a link in it"));
    assert_eq!(hub.changes(before), ["back_up jira"; 2]);
    has_own("no backup");
    hub.fake.mend(ONLY, "back_up");

    hub.fake.fail(ONLY, "install_copy", "agy said no");
    hub.put_row(true, false);
    let before = hub.fake.calls().len();
    assert_eq!(hub.settle().as_deref(), Some("agy said no"));
    let once = ["back_up jira", "install_copy jira", "compare jira"];
    assert_eq!(hub.changes(before), [once, once].concat());
    has_own("nothing broken");

    let [fewer, longer] = broken_files();
    hub.fake.fail(ONLY, "compare", "it cannot be read");
    for (what, left) in [
        ("cannot be compared", Some(some_files())),
        ("a file less", Some(fewer.clone())),
        ("another size", Some(longer)),
        ("gone", None),
    ] {
        hub.fake.break_own(ONLY, left);
        hub.put_row(true, false);
        let before = hub.fake.calls().len();
        assert_eq!(hub.settle().as_deref(), Some("agy said no"), "{what}");
        let changes = hub.changes(before);
        let put_back = changes.iter().filter(|call| *call == "put_back jira");
        assert_eq!(put_back.count(), 2, "{what}: {changes:?}");
        has_own(what);
        hub.fake.mend(ONLY, "compare");
    }

    for (what, left) in [("a file less", Some(fewer)), ("gone", None)] {
        hub.fake.break_own(ONLY, left);
        hub.fake.fail(ONLY, "install_copy", "agy said no");
        hub.fake.fail(ONLY, "put_back", "nor this");
        hub.put_row(true, false);
        hub.settle().unwrap();
        assert_eq!(hub.row().as_deref(), Some("1  0"), "{what}");
        hub.assert_backup(Some(&some_files()));
        hub.fake.mend(ONLY, "install_copy");
        hub.fake.fail(ONLY, "put_back", "nor this");
        let why = "Your own copy couldn't be put back: nor this";
        assert_eq!(hub.settle().as_deref(), Some(why), "{what}");
        assert_eq!(hub.pending(), json!({ "error": why }));
        hub.fake.mend(ONLY, "put_back");
        hub.fake.fail(ONLY, "install_copy", "agy said no");
        let before = hub.fake.calls().len();
        hub.settle().unwrap();
        let changes = hub.changes(before);
        let first = changes.iter().find(|call| *call != "compare jira");
        assert_eq!(first.unwrap(), "put_back jira", "{what}");
        has_own(what);
    }
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

struct Three {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    market: String,
}

impl Three {
    fn new(with_own: &[(&str, bool)]) -> Three {
        let (c, cookie, fake, ids) = core_with_agents(&KINDS);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let files = [
            ("jira/skills/a/SKILL.md", SKILL),
            ("jira/.claude-plugin/plugin.json", &*versioned("3.0.0")),
        ];
        let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
        let market = add(&c, &cookie, &repo.url());
        for (kind, on) in with_own {
            let from = (*kind != "agy").then_some("qa");
            fake.put(kind, own("jira", from, "1.0.0", *on));
        }
        Three {
            c,
            cookie,
            fake,
            ids,
            market,
        }
    }

    fn install(&self) {
        let files = [
            ("skills/a/SKILL.md", SKILL),
            (".claude-plugin/plugin.json", &*versioned("2.0.0")),
        ];
        put_in_store(&self.c, &self.market, "jira", &files);
    }

    fn post(&self, agents: &[usize]) -> Resp {
        let ids: Vec<&String> = agents.iter().map(|at| &self.ids[*at]).collect();
        let body = json!({ "marketplace": self.market, "plugin": "jira", "agents": ids });
        let path = "/api/plugins/move";
        browser(&self.c, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    fn move_in(&self, agents: &[usize]) -> Option<Value> {
        ended(&self.c, &self.cookie, &started(&self.post(agents)))
    }

    fn has(&self, kind: &str) -> Vec<String> {
        let mut plugins = self.fake.plugins(kind);
        plugins.retain(|p| p.name == "jira");
        let text = |p: Found| {
            let whose = if p.ours { "ours" } else { "own" };
            format!("{whose} {} {}", p.version.unwrap_or_default(), p.enabled)
        };
        plugins.into_iter().map(text).collect()
    }

    fn to_move(&self, agent: usize) -> Value {
        let theirs = outside(&self.c, &self.cookie, &self.ids[agent]);
        let theirs = theirs["plugins"].as_array().unwrap();
        assert_eq!(theirs.len(), 1, "{theirs:?}");
        theirs[0]["move"].clone()
    }

    fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.c.db().query_row(&sql, [], |r| r.get(0)).unwrap()
    }
}

fn left_for(hub: &Three, at: usize) -> Option<String> {
    let sql = "SELECT group_concat(is_on || ' ' || coalesce(own, '-') || ' ' || had_ours || ' '
                   || coalesce(error, '-'))
               FROM plugin_pending WHERE agent_id = ?1";
    let id = &hub.ids[at];
    hub.c.db().query_row(sql, [id], |r| r.get(0)).unwrap()
}

#[test]
fn the_others_get_it_once_it_is_moved() {
    let hub = Three::new(&[("claude", false)]);
    let others = json!([hub.ids[1], hub.ids[2]]);
    assert_eq!(hub.to_move(0)["others"], others);
    let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
               VALUES (?1, 'jira', 0, NULL, 1, 'old')";
    hub.c.db().execute(sql, [&hub.ids[1]]).unwrap();
    let held = hub.fake.hold("claude", "install_copy");
    let id = started(&hub.post(&[0]));
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    assert_eq!(left_for(&hub, 1).as_deref(), Some("1 - 0 -"));
    assert_eq!(left_for(&hub, 2).as_deref(), Some("1 - 0 -"));
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);
    assert_eq!(hub.has("claude"), ["ours 3.0.0 false"]);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 true"]);
    assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
    assert_eq!(hub.count("plugin_pending"), 0);

    let hub = Three::new(&[("claude", true)]);
    hub.install();
    assert_eq!(hub.to_move(0)["others"], json!([]));
    assert_eq!(hub.move_in(&[0]), None);
    assert_eq!(hub.has("claude"), ["ours 2.0.0 true"]);
    assert!(hub.has("codex").is_empty() && hub.has("agy").is_empty());
}
