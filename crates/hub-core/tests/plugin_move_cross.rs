//! Moving plugins to the Hub (PRD-55) on another machine, and the backups once an agent was removed.
//! The other tests of the moves are in hub-plugins.

#![cfg(feature = "test-hooks")]

mod common;

use std::path::PathBuf;

use common::live::wait_until;
use common::machines::{browser, connect_to, with_token};
use common::plugins::{
    FakePlugins, Files, Repo, SKILL, add, assert_error, core_with_agents, core_with_agents_and,
    ended, install as put_in_store, jobs, names_in, own, plugins_dir, read_files, some_files,
    started, store, write,
};
use common::{TestCore, sign_in};
use hub_agent::plugins::{Found, Marker};
use serde_json::{Value, json};

/// A marketplace called `name` offering each of `plugins` from the folder of its name.
fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

fn versioned(version: &str) -> String {
    json!({ "version": version }).to_string()
}
/// Goes by name alone.
const ONLY: &str = "agy";

/// One agent of a kind, with `jira` 1 of the user's own, which the store has as version 2.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    id: String,
    kind: &'static str,
}

impl Hub {
    fn new(kind: &'static str, on: bool) -> Hub {
        let (c, cookie, fake, ids) = core_with_agents(&[kind]);
        let from = match kind {
            ONLY => {
                fake.have_one_per_name(kind);
                None
            }
            _ => {
                fake.turn_on_copies(kind);
                Some("qa")
            }
        };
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
        fake.put(kind, own("jira", from, "1.0.0", on));
        Hub {
            c,
            cookie,
            fake,
            id: ids[0].clone(),
            kind,
        }
    }

    /// Writes down that the user's own is to be moved.
    fn put_row(&self, on: bool, had_ours: bool) {
        let from = if self.kind == ONLY { "" } else { "qa" };
        let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, 'jira', ?2, ?3, ?4, NULL)";
        let db = self.c.db();
        db.execute(sql, (&self.id, on, from, had_ours)).unwrap();
    }

    /// `is_on own had_ours` of what is left to do.
    fn row(&self) -> Option<String> {
        let sql = "SELECT group_concat(is_on || ' ' || own || ' ' || had_ours) FROM plugin_pending";
        self.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    /// Starts the core again and waits for what it goes on with, which it tries once.
    fn go_on(&mut self) {
        self.restart();
        wait_until("the start to go on", || {
            let jobs = jobs(&self.c, &self.cookie);
            jobs.iter().all(|job| job["state"] == "failed")
        });
    }

    /// The versions in the agent, each with whether it is on, the user's own first.
    fn has(&self) -> Vec<(bool, String, bool)> {
        let mut plugins = self.fake.plugins(self.kind);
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

    fn backup(&self) -> PathBuf {
        plugins_dir(&self.c, "backup").join(&self.id).join("jira")
    }

    /// `backed_up` files are in the backup, and nothing unfinished is beside it.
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

    fn put_backup(&self, files: &Files) {
        for (rel, text) in files {
            write(&self.backup(), rel, text);
        }
    }
}

fn users(on: bool) -> (bool, String, bool) {
    (false, "1.0.0".into(), on)
}

#[test]
fn a_restart_keeps_the_backups() {
    let mut hub = Hub::new(ONLY, true);
    let left = hub.backup().with_file_name(".tmp-01A");
    let mut files = some_files();
    files.insert("mine.txt".into(), "changed".into());
    // The agent it was of is not in the Hub any more.
    let r = with_token(&hub.c, "DELETE", &format!("/api/agents/{}", hub.id), None);
    assert_eq!(r.status, 204, "{}", r.body);
    hub.put_backup(&files);
    write(&left, "plugin.json", "{}");
    hub.restart();
    hub.assert_backup(Some(&files));

    let mut hub = Hub::new(ONLY, true);
    hub.put_backup(&files);
    write(&hub.backup().with_file_name(".tmp-01A"), "x", "x");
    hub.fake.take(ONLY, "jira");
    hub.put_row(true, false);
    hub.go_on();
    assert_eq!(hub.has(), [users(true)]);
    assert_eq!(hub.fake.files(ONLY, "jira"), files);
    assert_eq!(hub.row(), None);
    hub.assert_backup(None);
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

/// Agents `A` to `C`, of [`KINDS`], and a marketplace `qa` that offers `jira` 3.
struct Three {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    market: String,
}

impl Three {
    /// Each kind of `with_own` has `jira` 1 of the user's own, and whether that is on.
    fn new(with_own: &[(&str, bool)]) -> Three {
        Three::with(with_own, &[], |_| {})
    }

    fn with(
        with_own: &[(&str, bool)],
        more: &[(&str, &str)],
        configure: impl FnOnce(&mut TestCore),
    ) -> Three {
        let (c, cookie, fake, ids) = core_with_agents_and(&KINDS, configure);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let mut files = vec![
            ("jira/skills/a/SKILL.md", SKILL),
            ("jira/.claude-plugin/plugin.json", r#"{"version":"3.0.0"}"#),
        ];
        files.extend(more);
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

    /// `ours 3.0.0 true` for each copy of `jira` in `kind`.
    fn has(&self, kind: &str) -> Vec<String> {
        let mut plugins = self.fake.plugins(kind);
        plugins.retain(|p| p.name == "jira");
        let text = |p: Found| {
            let whose = if p.ours { "ours" } else { "own" };
            format!("{whose} {} {}", p.version.unwrap_or_default(), p.enabled)
        };
        plugins.into_iter().map(text).collect()
    }

    fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.c.db().query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    /// Neither the store nor an agent has the Hub's, and nothing is left to do.
    fn assert_untouched(&self) {
        assert_eq!(names_in(&store(&self.c).join("plugins")), [""; 0]);
        for kind in KINDS {
            let has = self.has(kind);
            assert!(has.iter().all(|copy| copy.starts_with("own ")), "{has:?}");
        }
        assert_eq!(self.count("plugin_pending"), 0);
        assert!(names_in(&plugins_dir(&self.c, "work")).is_empty());
    }
}

#[test]
fn on_another_machine() {
    let there = Three::new(&[("claude", true)]);
    let here = Three::new(&[("claude", true)]);
    connect_to(&here.c, "m1", &there.c);
    let calls = here.fake.calls();
    let body = json!({ "marketplace": there.market, "plugin": "jira", "agents": [there.ids[0]] });
    let body = body.to_string();
    let path = "/api/machines/m1/api/plugins/move";
    let r = with_token(&here.c, "POST", path, Some(&body));
    assert_error(&r, 403, "BROWSER_ONLY");
    assert!(jobs(&there.c, &there.cookie).is_empty());
    let r = browser(&here.c, &here.cookie, "POST", path, Some(&body));
    assert_eq!(ended(&there.c, &there.cookie, &started(&r)), None);
    assert_eq!(there.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(here.has("claude"), ["own 1.0.0 true"]);
    assert_eq!(here.fake.calls(), calls);
    here.assert_untouched();
}
