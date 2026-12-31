use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::alone::{Alone, url_of};
use crate::auto::Behind;
use crate::marketplaces::set_auto_update;
use crate::store;
use crate::testing::{MCP, SKILL, offering, row, states};

async fn look(alone: &Alone) {
    auto::look(alone.inner(), &mut alone.inner().lock(), Found::default());
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the end of the look", is_idle).await;
}

#[tokio::test]
async fn nobody_listens() {
    let alone = Alone::start(&["claude"]).await;
    let owed = async || {
        let db = &alone.inner().settings.db;
        db.call(|c| owed(c, "jira")).await.unwrap()
    };
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    alone.fake.keep_copies("claude");
    alone.fake.fail("claude", "install_copy", "no");
    alone.offer("c2", &[("jira", "2")]).await;
    assert!(alone.inner().settings.notices.is_closed());
    look(&alone).await;
    assert!(owed().await.is_some());
    alone.fake.mend("claude", "install_copy");
    look(&alone).await;
    assert_eq!(owed().await, None);
    let log = alone.log();
    assert!(log.contains("INFO"), "{log}");
    assert!(!log.contains("ERROR"), "{log}");
    alone.plugins.shutdown().await;
}

const NOW: i64 = 1_800_000_000;
const WORK: &str = "C:\\Users\\a b\\plugins\\work";

fn plugin(name: &str) -> Plugin {
    Plugin {
        name: name.into(),
        marketplace: "01M".into(),
        content: Some("c1".into()),
        is_on: true,
        kept: Kept::default(),
    }
}

fn marketplace() -> Marketplace {
    Marketplace {
        id: "01M".into(),
        name: "qa".into(),
        is_on: true,
        kept: Kept::default(),
    }
}

fn looked(store: Store, behind: &[(&str, &str)]) -> Looked {
    let behind = behind.iter().map(|(agent, why)| Behind {
        agent: agent.to_string(),
        name: agent.to_uppercase(),
        why: why.to_string(),
    });
    Looked {
        plugin: "jira".into(),
        store,
        behind: behind.collect(),
    }
}

fn not_replaced(code: &'static str, message: &str, content: &str) -> Looked {
    let store = Store::NotReplaced {
        why: Failure::new(code, message),
        content: Some(content.into()),
    };
    looked(store, &[])
}

fn cant_install(blocked: Install, id: &str) -> Looked {
    let store = Store::CantInstall {
        blocked,
        extras: vec!["hooks".into()],
        id: id.into(),
    };
    looked(store, &[])
}

fn found(succeeded: bool, failed: &[(Option<&str>, &str)]) -> Found {
    let failed = failed.iter().map(|(plugin, message)| NotChecked {
        marketplace: "01M".into(),
        plugin: plugin.map(str::to_string),
        why: Failure::new("DOWNLOAD_FAILED", message),
    });
    Found {
        succeeded: succeeded.then(|| "01M".to_string()).into_iter().collect(),
        failed: failed.collect(),
    }
}

fn tell(
    now: i64,
    found: &Found,
    looked: Option<Looked>,
    plugin: &mut Plugin,
    marketplace: &mut Marketplace,
) -> Vec<String> {
    let over = Over {
        now,
        work: Path::new(WORK),
        found,
        looked: looked.as_slice(),
    };
    let told = work_out(
        &over,
        std::slice::from_mut(plugin),
        std::slice::from_mut(marketplace),
    );
    let code = |problem: Problem| format!("{} {}", problem.kind, problem.why["code"]);
    told.into_iter().map(|p| code(p).replace('"', "")).collect()
}

fn id(looked: Looked) -> String {
    let over = Over {
        now: NOW,
        work: Path::new(WORK),
        found: &Found::default(),
        looked: &[],
    };
    let mut problems = of_update(&over, &plugin("jira"), &looked);
    assert_eq!(problems.len(), 1);
    problems.remove(0).id
}

#[test]
fn the_same_problem() {
    let failed = |message: &str| id(not_replaced("DOWNLOAD_FAILED", message, "c2"));
    let git = "Failed to connect to a.b port 443 after 21034 ms: no";
    assert_eq!(failed(git), failed(&git.replace("21034", "9")));
    assert_ne!(failed(git), failed(&git.replace("connect", "speak")));
    let there = failed(&format!("cannot open '{WORK}\\01KA\\new': no"));
    let slashed = WORK.replace('\\', "/");
    assert_eq!(
        failed(&format!("cannot open '{slashed}/01KBX/new/a.txt': no")),
        there
    );
    assert_ne!(failed("cannot open 'C:/else/new': no"), there);
    assert_ne!(failed(&format!("cannot open '{WORK}\\01KA': yes")), there);
    let twice = |a: &str, b: &str| failed(&format!("{WORK}\\{a} {slashed}/{b}"));
    assert_eq!(twice("x", "y"), twice("z", "w/v"));
    assert_eq!(
        without_what_changes("at 12: no", Path::new(WORK)),
        "at : no"
    );

    let official = "https://github.com/anthropics/claude-plugins-official/";
    let after = |ms: &str| {
        format!(
            "fatal: unable to access '{official}': Failed to connect to github.com port 443 after \
             {ms} ms: Could not connect to server"
        )
    };
    let no_host =
        format!("fatal: unable to access '{official}': Could not resolve host: github.com");
    let masked = |text: &str| Failure::new("X", text).message;
    let in_agent = |text: &str| id(looked(Store::Same, &[("a", &masked(text))]));
    let in_check = |text: &str| {
        let over = Over {
            now: NOW,
            work: Path::new(WORK),
            found: &Found::default(),
            looked: &[],
        };
        not_checked(&over, "qa", &Failure::new("DOWNLOAD_FAILED", text)).id
    };
    for digits in 1..=6 {
        let (first, this) = (after("7"), after(&"2".repeat(digits)));
        assert!(masked(&this).ends_with('…'));
        assert_eq!(failed(&this), failed(&first), "{digits}");
        assert_eq!(in_agent(&this), in_agent(&first), "{digits}");
        assert_eq!(in_check(&this), in_check(&first), "{digits}");
    }
    assert_ne!(failed(&no_host), failed(&after("7")));
    assert_ne!(in_agent(&no_host), in_agent(&after("7")));
    assert_ne!(in_check(&no_host), in_check(&after("7")));
    let long = "x".repeat(MESSAGE_CHARS / 8 * 7).replace("xxxx", "xxx ");
    assert_ne!(failed(&format!("{long}a")), failed(&format!("{long}b")));

    assert_ne!(id(not_replaced("IN_USE", git, "c2")), failed(git));
    assert_ne!(id(not_replaced("DOWNLOAD_FAILED", git, "c3")), failed(git));

    let blocked = |blocked, content: &str| id(cant_install(blocked, content));
    assert_eq!(blocked(Install::Extras, "x"), blocked(Install::Extras, "x"));
    assert_ne!(blocked(Install::Extras, "x"), blocked(Install::Extras, "y"));
    assert_ne!(blocked(Install::Extras, "x"), blocked(Install::Empty, "x"));

    let behind = |behind: &[(&str, &str)]| id(looked(Store::Same, behind));
    let both = behind(&[("a1", "no 5"), ("b", "busy")]);
    assert_eq!(behind(&[("b", "busy"), ("a1", "no 17")]), both);
    assert_ne!(behind(&[("a2", "no 5"), ("b", "busy")]), both);
    assert_ne!(behind(&[("a1", "busy"), ("b", "no 5")]), both);
    assert_ne!(behind(&[("a1", "no 5")]), both);
}

#[test]
fn a_day_has_to_pass() {
    const DAY: i64 = 24 * 60 * 60;
    let (mut jira, mut qa) = (plugin("jira"), marketplace());
    let failing = || Some(not_replaced("IN_USE", "x", "c2"));
    let nothing = Found::default();
    let mut at = |now, looked| tell(now, &nothing, looked, &mut jira, &mut qa);
    assert!(at(NOW, failing()).is_empty());
    assert!(at(NOW + DAY - 1, failing()).is_empty());
    assert_eq!(at(NOW + DAY, failing()), ["update IN_USE"]);
    assert!(at(NOW + 2 * DAY, failing()).is_empty());
    assert_eq!(jira.kept.failing_since, Some(NOW));

    jira.kept = Kept::default();
    let mut at = |now, looked| tell(now, &nothing, looked, &mut jira, &mut qa);
    assert!(at(NOW, failing()).is_empty());
    assert!(at(NOW - DAY, failing()).is_empty());
    assert!(at(NOW - 1, failing()).is_empty());
    assert_eq!(at(NOW, failing()), ["update IN_USE"]);
}

#[test]
fn one_at_a_time() {
    const DAY: i64 = 24 * 60 * 60;
    let (mut jira, mut qa) = (plugin("jira"), marketplace());
    let far = found(true, &[(Some("JIRA"), "gone")]);
    let all = || {
        let mut all = cant_install(Install::Extras, "x");
        all.behind = looked(Store::Same, &[("a", "no")]).behind;
        Some(all)
    };
    let mut at = |now, looked| tell(now, &far, looked, &mut jira, &mut qa);
    assert_eq!(at(NOW, all()), ["update CANT_INSTALL"]);
    assert!(at(NOW + 1, all()).is_empty());
    assert_eq!(at(NOW + DAY, all()), ["update AGENTS_FAILED"]);
    assert_eq!(at(NOW + DAY, all()), ["check DOWNLOAD_FAILED"]);
    assert!(at(NOW + 9 * DAY, all()).is_empty());
    assert_eq!(jira.kept.told.len(), 3);
    let nothing = Found::default();
    let only = Some(cant_install(Install::Extras, "x"));
    assert!(tell(NOW + 9 * DAY, &nothing, only, &mut jira, &mut qa).is_empty());
    assert_eq!((jira.kept.failing_since, jira.kept.told.len()), (None, 3));

    let mut jira = Plugin {
        is_on: false,
        ..plugin("jira")
    };
    assert!(tell(NOW, &far, all(), &mut jira, &mut qa).is_empty());
    let told = tell(NOW + DAY, &far, all(), &mut jira, &mut qa);
    assert_eq!(told, ["check DOWNLOAD_FAILED"]);
    qa.is_on = false;
    jira.kept = Kept::default();
    let far = found(false, &[(Some("jira"), "gone"), (None, "gone")]);
    assert!(tell(NOW, &far, all(), &mut jira, &mut qa).is_empty());
    assert_eq!((&jira.kept, &qa.kept), (&Kept::default(), &Kept::default()));
}

#[test]
fn what_is_forgotten_when() {
    let old = || Kept {
        failing_since: Some(NOW - 5),
        told: vec!["x".into()],
    };
    let gone = Kept::default;
    fn left(
        (is_on, has_marketplace): (bool, bool),
        found: &Found,
        looked: Option<Looked>,
        old: Kept,
    ) -> (Kept, Kept) {
        let (mut jira, mut qa) = (plugin("jira"), marketplace());
        (jira.kept, qa.kept, qa.is_on) = (old.clone(), old, is_on);
        if !has_marketplace {
            jira.marketplace = "gone".into();
        }
        assert!(tell(NOW, found, looked, &mut jira, &mut qa).is_empty());
        (jira.kept, qa.kept)
    }
    let on = (true, true);
    let same = || Some(looked(Store::Same, &[]));
    let unknown = || Some(looked(Store::Unknown, &[]));
    let (works, fails, nothing) = (
        found(true, &[]),
        found(false, &[(None, "x")]),
        Found::default(),
    );

    assert_eq!(left(on, &works, same(), old()), (gone(), gone()));
    assert_eq!(left(on, &fails, same(), old()), (gone(), old()));
    assert_eq!(left(on, &nothing, same(), old()), (old(), old()));
    assert_eq!(left(on, &nothing, None, old()), (old(), old()));
    let other = found(true, &[(Some("wiki"), "x")]);
    assert_eq!(left(on, &other, same(), old()), (gone(), gone()));
    let other = found(false, &[(Some("wiki"), "x")]);
    assert_eq!(left(on, &other, same(), old()), (old(), old()));
    assert_eq!(
        left((false, true), &nothing, same(), old()),
        (gone(), old())
    );
    assert_eq!(
        left((true, false), &nothing, same(), old()),
        (gone(), old())
    );
    assert_eq!(left(on, &works, None, old()), (old(), gone()));
    assert_eq!(left((false, true), &nothing, None, old()), (old(), old()));
    let off = |found: &Found| {
        let mut jira = Plugin {
            is_on: false,
            kept: old(),
            ..plugin("jira")
        };
        tell(NOW, found, None, &mut jira, &mut marketplace());
        jira.kept
    };
    assert_eq!([off(&works), off(&fails)], [gone(), gone()]);
    assert_eq!(off(&nothing), old());
    assert_eq!(left(on, &works, unknown(), old()), (old(), gone()));

    let since = |failing_since, told: &[&str]| Kept {
        failing_since,
        told: told.iter().map(|id| id.to_string()).collect(),
    };
    let behind = |store| Some(looked(store, &[("a", "no")]));
    let replaced = Some(looked(Store::Replaced, &[]));
    assert_eq!(left(on, &nothing, replaced, old()).0, gone());
    let replaced = left(on, &nothing, behind(Store::Replaced), old()).0;
    assert_eq!(replaced, since(Some(NOW), &[]));
    for store in [Store::Same, Store::Unknown] {
        assert_eq!(left(on, &works, behind(store), old()).0, old());
    }

    let dir = tempfile::tempdir().unwrap();
    let c = store::open(dir.path()).unwrap();
    c.execute_batch(
        "INSERT INTO plugin_marketplaces
             (id, name, url, url_key, commit_id, refreshed_at, added_at, failing_since, told)
         VALUES ('01M', 'qa', 'x', 'x', 'c', 1, 1, 7, '[\"x\"]');
         INSERT INTO plugin_auto (plugin, failing_since, told) VALUES ('jira', 7, '[\"x\"]');",
    )
    .unwrap();
    let read = |table: &str| {
        let sql = format!("SELECT failing_since, told FROM {table}");
        let row = c.query_row(&sql, [], |r| kept(r.get(0)?, r.get(1)?));
        row.optional().unwrap()
    };
    let all = || [read("plugin_auto"), read("plugin_marketplaces")];
    let set = |on| {
        let changed = [auto::set(&c, "jira", on), set_auto_update(&c, "01M", on)];
        changed.map(Result::unwrap)
    };
    let kept = || Some(since(Some(7), &["x"]));
    assert_eq!(set(true), [false; 2]);
    assert_eq!(all(), [kept(), kept()]);
    assert_eq!(set(false), [true; 2]);
    assert_eq!(all(), [Some(gone()), Some(gone())]);
    c.execute_batch("UPDATE plugin_auto SET failing_since = 7, told = '[\"x\"]'")
        .unwrap();
    assert_eq!(set(true), [true; 2]);
    assert_eq!(all(), [kept(), Some(gone())]);
    auto::forget(&c, "jira").unwrap();
    assert_eq!(read("plugin_auto"), None);
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const HOUR: i64 = 60 * 60;

struct Told(UnboundedReceiver<Value>);

impl Told {
    fn next(&mut self) -> Value {
        let mut told = self.0.try_recv().expect("nothing was told");
        let id = told.as_object_mut().unwrap().remove("id").unwrap();
        assert_eq!(id.as_str().unwrap().len(), 26, "{id}");
        told
    }

    fn is_all(&mut self) {
        assert_eq!(self.0.try_recv().ok(), None);
    }
}

async fn listening() -> (Alone, String, Told) {
    let (notices, told) = unbounded_channel();
    let installed = Alone::with_two_installed(&KINDS, |knobs| {
        knobs.auto = true;
        knobs.notices = notices;
    });
    let (alone, id) = installed.await;
    (alone, id, Told(told))
}

fn all_updated(plugins: &[(&str, &str, &[&str])]) -> Value {
    let plugin = |(name, version, off): &(&str, &str, &[&str])| json!({ "name": name, "version": version, "off": off });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "event": "updated", "plugins": plugins })
}

fn both_updated(version: &str) -> Value {
    all_updated(&[("jira", version, &[]), ("wiki", version, &[])])
}

fn problems(problems: &[Value]) -> Value {
    json!({ "event": "failed", "problems": problems })
}

fn has_hooks(name: &str) -> Value {
    let why = json!({
        "code": "CANT_INSTALL",
        "message": "This plugin can't be installed.",
        "blocked": "extras",
        "extras": ["hooks"],
    });
    json!({ "kind": "update", "name": name, "why": why })
}

fn codex_failed(name: &str) -> Value {
    let why = json!({
        "code": "AGENTS_FAILED",
        "message": "Couldn't change CODEX",
        "failures": [{ "agent": "CODEX", "message": "no" }],
    });
    json!({ "kind": "update", "name": name, "why": why })
}

fn is_gone(marketplace: &str) -> Value {
    let why = json!({ "code": "DOWNLOAD_FAILED", "message": "it is gone" });
    json!({ "kind": "check", "name": marketplace, "why": why })
}

async fn owed_for(alone: &Alone, plugin: &'static str) -> Option<Owed> {
    alone.db(move |c| owed(c, plugin)).await
}

async fn owe_for(alone: &Alone, plugin: &'static str, content: Option<String>, off: &[&str]) {
    let owed = Owed {
        content: content.unwrap(),
        off: off.iter().map(|id| id.to_string()).collect(),
    };
    alone.db(move |c| owe(c, plugin, Some(&owed))).await;
}

async fn plugin_fails(alone: &Alone, plugin: &'static str) -> Option<i64> {
    let sql = "SELECT max(failing_since) FROM plugin_auto WHERE plugin = ?1";
    alone
        .db(move |c| c.query_row(sql, [plugin], |r| r.get(0)))
        .await
}

async fn marketplace_fails(alone: &Alone, id: &str) -> Option<i64> {
    let (sql, id) = (
        "SELECT failing_since FROM plugin_marketplaces WHERE id = ?1",
        id.to_string(),
    );
    alone
        .db(move |c| c.query_row(sql, [id], |r| r.get(0)))
        .await
}

async fn only_wiki_is_told(alone: &Alone, told: &mut Told, secs: i64) {
    let version = row(&alone.list().await, "wiki")["version"].clone();
    owe_for(alone, "wiki", alone.marker("wiki").content, &[]).await;
    alone.later(secs).await;
    let expected = all_updated(&[("wiki", version.as_str().unwrap(), &[])]);
    assert_eq!(told.next(), expected);
    told.is_all();
}

async fn all_keep_copies(alone: &Alone) {
    alone.fake.keep_copies("claude");
    alone.look_and_rest().await;
    for name in ["jira", "wiki"] {
        assert_eq!(alone.copy_of(name, "claude"), Some((true, true)));
    }
}

fn all_fail(alone: &Alone) {
    for kind in KINDS {
        alone.fake.fail(kind, "install_copy", "no");
    }
}

const ALL_LEFT: [&str; 6] = [
    "agy jira on - no",
    "claude jira on - no",
    "codex jira on - no",
    "agy wiki on - no",
    "claude wiki on - no",
    "codex wiki on - no",
];

#[tokio::test]
async fn what_was_updated_is_told_in_one() {
    let (alone, id, mut told) = listening().await;
    alone.commit_two("2", &[("wiki/.claude-plugin/plugin.json", "{}")]);
    alone.refresh_and_rest(&id).await;
    let mut expected = both_updated("2.0.0");
    expected["plugins"][1]["version"] = Value::Null;
    assert_eq!(told.next(), expected);
    assert_eq!(owed_for(&alone, "jira").await, None);
    told.is_all();
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn says_where_it_was_turned_off() {
    let (alone, id, mut told) = listening().await;
    assert_eq!(alone.switch("wiki", "codex", false).await, None);
    alone.fake.cannot_use("codex", "odd");
    alone.commit_two("2", &[("jira/.mcp.json", MCP), ("wiki/.mcp.json", MCP)]);
    alone.refresh_and_rest(&id).await;
    let expected = all_updated(&[("jira", "2.0.0", &["CODEX"]), ("wiki", "2.0.0", &[])]);
    assert_eq!(told.next(), expected);
    alone.commit_two("3", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), both_updated("3.0.0"));
    told.is_all();
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn told_once_an_agent_has_it() {
    let (alone, id, mut told) = listening().await;
    all_keep_copies(&alone).await;
    alone.fake.fail("codex", "install_copy", "no");
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), both_updated("2.0.0"));
    let of_codex = ["codex jira on - no", "codex wiki on - no"];
    assert_eq!(alone.left_by_plugin().await, of_codex);
    alone.fake.mend("codex", "install_copy");
    alone.later(HOUR).await;
    assert_eq!(alone.left_by_plugin().await, [""; 0]);

    all_fail(&alone);
    alone.commit_two("3", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.left_by_plugin().await, ALL_LEFT);
    told.is_all();
    alone.fake.mend("claude", "install_copy");
    alone.later(HOUR).await;
    assert_eq!(told.next(), both_updated("3.0.0"));
    alone.fake.mend("codex", "install_copy");
    alone.fake.mend("agy", "install_copy");
    alone.later(HOUR).await;
    assert_eq!(alone.left_by_plugin().await, [""; 0]);

    all_fail(&alone);
    alone.fake.cannot_use("codex", "odd");
    alone.commit_two("4", &[("wiki/.mcp.json", MCP)]);
    alone.refresh_and_rest(&id).await;
    let mut left = ALL_LEFT;
    left[5] = "codex wiki off - no";
    assert_eq!(alone.left_by_plugin().await, left);
    alone.commit_two("5", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.in_store("wiki"), "5");
    assert_eq!(alone.left_by_plugin().await, left);
    told.is_all();
    alone.fake.mend("claude", "install_copy");
    alone.later(HOUR).await;
    let expected = all_updated(&[("jira", "5.0.0", &[]), ("wiki", "5.0.0", &["CODEX"])]);
    assert_eq!(told.next(), expected);
    told.is_all();
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_users_own_update_is_not_told() {
    let (alone, id, mut told) = listening().await;
    alone.set_auto("jira", false).await;
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), all_updated(&[("wiki", "2.0.0", &[])]));
    owe_for(&alone, "jira", alone.marker("jira").content, &[]).await;
    assert_eq!(alone.update().await, None);
    assert_eq!(alone.in_store("jira"), "2");
    assert_eq!(owed_for(&alone, "jira").await, None);
    alone.refresh_and_rest(&id).await;
    told.is_all();
    alone.commit_two("3", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), all_updated(&[("wiki", "3.0.0", &[])]));
    told.is_all();
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_a_stop_kept_from_being_told() {
    let (mut alone, id, mut told) = listening().await;
    let content = alone.marker("jira").content;
    owe_for(&alone, "jira", content, &["codex", "gone"]).await;
    let other = Some("of one that did not get there".to_string());
    owe_for(&alone, "wiki", other, &[]).await;
    alone.restart().await;
    alone.look_and_rest().await;
    assert_eq!(told.next(), all_updated(&[("jira", "1.0.0", &["CODEX"])]));
    for name in ["jira", "wiki"] {
        assert_eq!(owed_for(&alone, name).await, None, "{name}");
    }
    alone.restart().await;
    alone.look_and_rest().await;
    told.is_all();
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), both_updated("2.0.0"));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn turning_it_on_tells_what_was_updated() {
    let (alone, id, mut told) = listening().await;
    alone.set_auto("jira", false).await;
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), all_updated(&[("wiki", "2.0.0", &[])]));
    told.is_all();
    alone.set_auto("jira", true).await;
    alone.quiet().await;
    assert_eq!(told.next(), all_updated(&[("jira", "2.0.0", &[])]));
    told.is_all();
    alone.plugins.shutdown().await;
}

/// Only Windows keeps a folder with an open file in it from being moved.
#[cfg(windows)]
#[tokio::test]
async fn one_that_was_not_replaced_is_not_told() {
    let (alone, id, mut told) = listening().await;
    all_keep_copies(&alone).await;
    let skill = "plugins/jira/skills/a/SKILL.md";
    let skill = alone.inner().store().join(skill);
    let why_not = async || row(&alone.list().await, "jira")["autoError"]["code"].clone();
    let open = std::fs::File::open(&skill).unwrap();
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), all_updated(&[("wiki", "2.0.0", &[])]));
    told.is_all();
    assert_eq!(why_not().await, "IN_USE");
    assert_eq!(owed_for(&alone, "jira").await, None);
    drop(open);

    all_fail(&alone);
    alone.later(HOUR).await;
    assert_eq!(alone.in_store("jira"), "2");
    assert_eq!(alone.left_by_plugin().await, ALL_LEFT[..3]);
    let owed = owed_for(&alone, "jira").await;
    assert!(owed.is_some());
    let open = std::fs::File::open(&skill).unwrap();
    alone.commit_two("3", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.in_store("wiki"), "3");
    assert_eq!(why_not().await, "IN_USE");
    assert_eq!(owed_for(&alone, "jira").await, owed);
    told.is_all();
    drop(open);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn at_most_two() {
    let (alone, _, mut told) = listening().await;
    let far = [("skills/a/SKILL.md", SKILL)];
    alone.git.commit(&url_of("far"), &far);
    let mut offered = offering("more", &["far"]);
    offered["plugins"][0]["source"] = json!({ "source": "url", "url": url_of("far") });
    let more = alone.add("more", &offered, &[]).await;
    assert_eq!(alone.take(&more, "far").await, None);
    alone.git.fail(&url_of("more"), "it is gone");
    alone.later(HOUR).await;
    assert!(marketplace_fails(&alone, &more).await.is_some());
    alone.commit_two("2", &[("jira/hooks/hooks.json", "{}")]);
    alone.later(24 * HOUR).await;
    assert_eq!(told.next(), all_updated(&[("wiki", "2.0.0", &[])]));
    let expected = problems(&[has_hooks("jira"), is_gone("more")]);
    assert_eq!(told.next(), expected);
    told.is_all();
    only_wiki_is_told(&alone, &mut told, HOUR).await;
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_restart_does_not_tell_it_again() {
    let (mut alone, id, mut told) = listening().await;
    alone.fake.fail("codex", "install_copy", "no");
    alone.commit_two("2", &[("jira/hooks/hooks.json", "{}")]);
    alone.refresh_and_rest(&id).await;
    let of_wiki = all_updated(&[("wiki", "2.0.0", &[])]);
    assert_eq!(told.next(), of_wiki);
    assert_eq!(told.next(), problems(&[has_hooks("jira")]));
    alone.git.fail(&url_of("qa"), "it is gone");
    alone.later(HOUR).await;
    assert!(marketplace_fails(&alone, &id).await.is_some());
    told.is_all();
    alone.later(24 * HOUR).await;
    let expected = problems(&[codex_failed("wiki"), is_gone("qa")]);
    assert_eq!(told.next(), expected);
    for _ in 0..2 {
        owe_for(&alone, "wiki", alone.marker("wiki").content, &[]).await;
        alone.restart().await;
        alone.look_and_rest().await;
        assert_eq!(told.next(), of_wiki);
        only_wiki_is_told(&alone, &mut told, HOUR).await;
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_is_off_or_gone_does_not_count() {
    let (alone, id, mut told) = listening().await;
    all_keep_copies(&alone).await;
    for name in ["jira", "wiki"] {
        assert_eq!(alone.switch(name, "agy", false).await, None);
    }
    alone.remove_cli("codex");
    let of_jira = states(&alone.list().await, "jira");
    assert_eq!(of_jira, ["off", "on", "unavailable"]);
    alone.fake.fail("claude", "install_copy", "no");
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    let left = ["claude jira on - no", "claude wiki on - no"];
    assert_eq!(alone.left_by_plugin().await, left);
    let tries = alone.count("claude install_copy wiki");
    alone.later(HOUR).await;
    assert!(alone.count("claude install_copy wiki") > tries);
    told.is_all();
    for name in ["jira", "wiki"] {
        assert!(owed_for(&alone, name).await.is_some(), "{name}");
    }
    assert_eq!(alone.left_by_plugin().await, left);
    alone.fake.mend("claude", "install_copy");
    alone.later(HOUR).await;
    assert_eq!(told.next(), both_updated("2.0.0"));
    told.is_all();
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn trying_it_oneself_does_not_start_over() {
    let (alone, id, mut told) = listening().await;
    alone.fake.fail("codex", "install_copy", "no");
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(told.next(), both_updated("2.0.0"));
    let left = ["codex jira on - no", "codex wiki on - no"];
    assert_eq!(alone.left_by_plugin().await, left);
    let since = plugin_fails(&alone, "wiki").await;
    assert!(since.is_some());
    alone.later(24 * HOUR).await;
    let both = [codex_failed("jira"), codex_failed("wiki")];
    assert_eq!(told.next(), problems(&both));

    let held = alone.fake.hold("codex", "install_copy");
    alone.clock.advance(HOUR);
    alone.look_around().await;
    let waiting = || {
        let mut jobs = alone.jobs();
        jobs.retain(|job| job["plugin"] == "wiki" && job["state"] == "waiting");
        jobs.first().map(|job| job["id"].clone())
    };
    let is_waiting = || waiting().is_some();
    alone.until("the Hub's own job", is_waiting).await;
    let asked = alone.plugins.settle("wiki".into(), "codex".into());
    let job = alone.begin(asked).await;
    assert_eq!(waiting(), Some(json!(job)));
    held.add_permits(999);
    assert!(alone.end_of(&job).await.is_some());
    alone.quiet().await;
    told.is_all();
    for secs in [HOUR, 24 * HOUR, HOUR] {
        only_wiki_is_told(&alone, &mut told, secs).await;
    }
    assert_eq!(plugin_fails(&alone, "wiki").await, since);
    alone.plugins.shutdown().await;
}
