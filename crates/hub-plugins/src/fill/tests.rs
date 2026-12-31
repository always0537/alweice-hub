use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use hub_agent::adapters;
use hub_agent_base::plugins::{Found, MARKER_FILE, Stamp, Unsupported};
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

use super::*;
use crate::alone::Alone;
use crate::service::{KEEP, LIMIT, PluginDrivers, SETTLE_LIMIT, SYNC, Settings};
use crate::store;
use crate::testing::{SKILL, found, own, row, states};

fn put_in_store(inner: &Inner, plugin: &str) {
    let dir = inner.store().join("plugins").join(plugin);
    std::fs::create_dir_all(dir.join("skills/a")).unwrap();
    std::fs::write(dir.join("skills/a/SKILL.md"), "---\nname: a\n---\n").unwrap();
    let marker = json!({
        "plugin": plugin, "marketplace": "01M", "marketplaceName": "qa", "commit": "c",
        "packedAt": "2026-12-26T00:00:00Z", "hub": "01H",
    });
    std::fs::write(dir.join(MARKER_FILE), marker.to_string()).unwrap();
}

async fn start(dir: &Path, asked: &Arc<AtomicUsize>) -> Plugins {
    let (home, bin) = (dir.join("home"), dir.join("bin"));
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    write_fake_cli(&bin, "claude", "1.0.0").unwrap();
    let asked = asked.clone();
    let plugins = Plugins::start(Settings {
        data_dir: dir.to_path_buf(),
        agent_env: Some(AgentEnv {
            home,
            search_path: Some(bin.into_os_string()),
        }),
        kinds: Kinds::new(adapters::ALL),
        drivers: Some(PluginDrivers(Arc::new(move |_: &str| {
            asked.fetch_add(1, Ordering::SeqCst);
            Arc::new(Unsupported)
        }))),
        db: Db::new(store::open(dir).unwrap()),
        clock: Arc::new(ManualClock::new(1_800_000_000)),
        log: Log::new(dir),
        git: None,
        limit: LIMIT,
        settle_limit: SETTLE_LIMIT,
        sync: SYNC,
        keep: KEEP,
        auto: false,
        publish: Arc::new(|_, _| {}),
        notices: tokio::sync::mpsc::unbounded_channel().0,
    });
    plugins.await.unwrap()
}

#[tokio::test]
async fn nobody_is_asked_without_a_plugin_or_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let plugins = start(dir.path(), &asked).await;
    let inner = &plugins.0;
    let add = "INSERT INTO agents (id, kind, dir_key, name, name_key)
               VALUES ('a', 'claude', '', 'A', 'a')";
    let run = |sql: &'static str| inner.settings.db.call(move |c| c.execute(sql, []));

    run(add).await.unwrap();
    assert!(unlike(inner, Look::All).await.unwrap().is_empty());
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    run("DELETE FROM agents").await.unwrap();
    put_in_store(inner, "jira");
    assert!(unlike(inner, Look::All).await.unwrap().is_empty());
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    run(add).await.unwrap();
    assert!(unlike(inner, Look::All).await.unwrap().is_empty());
    assert!(asked.load(Ordering::SeqCst) > 0);
    plugins.shutdown().await;
}

async fn filled(alone: &Alone) {
    let is_done = || {
        let held = alone.inner().lock();
        !held.fill.is_looking && held.unfinished_tasks().is_empty()
    };
    alone.until("the agents to be left alone", is_done).await;
}

#[tokio::test]
async fn a_new_agent_starts_off() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.add_agent("codex").await;
    alone.plugins.fill();
    filled(&alone).await;
    let last = "codex set_on jira false";
    assert_eq!(alone.changes().last().map(String::as_str), Some(last));
    assert_eq!(states(&alone.list().await, "jira"), ["on", "off"]);
    assert_eq!(alone.switch("jira", "codex", true).await, None);
    assert_eq!(states(&alone.list().await, "jira"), ["on", "on"]);
    alone.plugins.shutdown().await;
}

async fn with_agents(kinds: &[&str]) -> Alone {
    let alone = Alone::start_with(kinds, |_| {}).await;
    alone.fake.turn_on_copies("codex");
    alone.fake.have_one_per_name("agy");
    alone
}

fn pack(alone: &Alone, plugin: &str) {
    alone.put_in_store("01GONE", plugin, &[("skills/a/SKILL.md", SKILL)]);
}

fn put(alone: &Alone, kind: &str, plugin: &str) {
    let there = Found {
        packed: Some(alone.marker(plugin)),
        ..found(plugin, true, true)
    };
    alone.fake.put(kind, there);
}

async fn check(alone: &Alone) {
    alone.plugins.check().await.unwrap();
    filled(alone).await;
}

fn has(alone: &Alone, kind: &str) -> Vec<String> {
    let mut plugins = alone.fake.plugins(kind);
    plugins.retain(|p| p.ours);
    plugins.sort_by(|a, b| a.name.cmp(&b.name));
    let text = |p: Found| format!("{} {}", p.name, p.enabled);
    plugins.into_iter().map(text).collect()
}

async fn undone(alone: &Alone, plugin: &str) -> Value {
    row(&alone.list().await, plugin)["agents"][0]["pending"].clone()
}

#[tokio::test]
async fn a_new_agent_gets_every_plugin() {
    let alone = with_agents(&["claude"]).await;
    for plugin in ["jira", "wiki"] {
        pack(&alone, plugin);
        put(&alone, "claude", plugin);
    }
    alone.add_agent("codex").await;
    alone.plugins.fill();
    filled(&alone).await;
    assert_eq!(has(&alone, "codex"), ["jira false", "wiki false"]);
    assert_eq!(has(&alone, "claude"), ["jira true", "wiki true"]);
    assert!(alone.pending().await.is_empty());
    assert!(alone.jobs().is_empty());
    let listed = alone.list().await;
    assert_eq!(states(&listed, "jira"), ["on", "off"]);
    assert_eq!(states(&listed, "wiki"), ["on", "off"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_is_missing_is_filled_in() {
    let mut alone = with_agents(&["claude", "codex"]).await;
    pack(&alone, "jira");
    pack(&alone, "wiki");
    put(&alone, "claude", "jira");
    put(&alone, "codex", "wiki");
    check(&alone).await;
    assert_eq!(has(&alone, "claude"), ["jira true", "wiki false"]);
    assert_eq!(has(&alone, "codex"), ["jira false", "wiki true"]);

    alone.fake.take("claude", "wiki");
    alone.restart().await;
    filled(&alone).await;
    assert_eq!(has(&alone, "claude"), ["jira true", "wiki false"]);
    assert!(alone.pending().await.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn it_is_a_job_like_that_of_a_start() {
    let alone = with_agents(&["claude"]).await;
    pack(&alone, "jira");
    let held = alone.fake.hold("claude", "install_copy");
    alone.plugins.check().await.unwrap();
    alone.held_at("claude", "install_copy").await;
    let shown = alone.jobs();
    assert_eq!(
        shown,
        [json!({
            "id": shown[0]["id"], "kind": "settle", "plugin": null, "marketplace": null,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "updating",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(alone.pending().await.len(), 1);
    assert_eq!(undone(&alone, "jira").await, Value::Null);
    held.add_permits(9);
    filled(&alone).await;
    assert_eq!(has(&alone, "claude"), ["jira false"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn agents_that_are_left_alone() {
    let alone = with_agents(&["claude", "codex", "agy"]).await;
    let fake = &alone.fake;
    let mcp = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", mcp)];
    alone.put_in_store("01GONE", "odd", &files);
    pack(&alone, "jira");
    fake.cannot_use("claude", "odd");
    fake.put("claude", own("Jira", Some("qa"), "1.0.0", true));
    fake.fail("codex", "list", "codex cannot be read");
    check(&alone).await;
    let asked = ["agy list", "claude list", "codex list"];
    let mut calls = fake.calls();
    calls.sort();
    assert_eq!(calls, asked);
    assert!(alone.jobs().is_empty());

    fake.mend("codex", "list");
    check(&alone).await;
    assert_eq!(has(&alone, "codex"), ["jira false", "odd false"]);
    assert!(has(&alone, "claude").is_empty());
    assert!(has(&alone, "agy").is_empty());

    fake.reset("codex");
    std::fs::remove_dir_all(alone.bin()).unwrap();
    std::fs::create_dir(alone.bin()).unwrap();
    alone.install_cli("claude");
    check(&alone).await;
    assert!(has(&alone, "codex").is_empty());
    alone.install_cli("codex");
    check(&alone).await;
    assert_eq!(has(&alone, "codex"), ["jira false", "odd false"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_stop_before_it_is_off() {
    let mut alone = with_agents(&["codex"]).await;
    pack(&alone, "jira");
    let held = alone.fake.hold("codex", "install_copy done");
    alone.plugins.check().await.unwrap();
    alone.held_at("codex", "install_copy done").await;
    assert_eq!(has(&alone, "codex"), ["jira true"]);
    alone.restart().await;
    held.add_permits(9);
    filled(&alone).await;
    assert_eq!(has(&alone, "codex"), ["jira false"]);
    assert!(alone.pending().await.is_empty());
    assert_eq!(
        alone.changes(),
        ["codex install_copy jira", "codex set_on jira false"]
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_fails_waits_for_its_user() {
    let alone = with_agents(&["claude", "codex"]).await;
    pack(&alone, "jira");
    let why = "claude said no";
    alone.fake.fail_times("claude", "install_copy", why, 1);
    check(&alone).await;
    assert_eq!(has(&alone, "codex"), ["jira false"]);
    assert!(has(&alone, "claude").is_empty());
    assert_eq!(undone(&alone, "jira").await["error"], why);
    let failures = json!([{ "agent": "claude", "message": why }]);
    assert_eq!(alone.jobs()[0]["failures"], failures);

    let before = alone.changes();
    check(&alone).await;
    assert_eq!(alone.changes(), before);
    assert_eq!(undone(&alone, "jira").await["error"], why);

    let again = alone.plugins.settle("jira".into(), "claude".into());
    assert_eq!(alone.ended(again).await, None);
    assert_eq!(has(&alone, "claude"), ["jira false"]);
    assert_eq!(undone(&alone, "jira").await, Value::Null);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_switch_goes_before_the_rest() {
    let alone = with_agents(&["claude"]).await;
    for plugin in ["a", "b", "c"] {
        pack(&alone, plugin);
    }
    let why = "claude said no";
    alone.fake.fail_times("claude", "install_copy", why, 1);
    let held = alone.fake.hold("claude", "install_copy");
    alone.plugins.check().await.unwrap();
    alone.held_at("claude", "install_copy").await;
    let asked = alone.plugins.switch("c".into(), "claude".into(), true);
    let switched = alone.begin(asked).await;
    held.add_permits(1);
    assert_eq!(alone.end_of(&switched).await, None);
    assert_eq!(
        alone.changes()[..2],
        ["claude install_copy a", "claude turn_on c"]
    );
    held.add_permits(9);
    filled(&alone).await;
    assert_eq!(has(&alone, "claude"), ["b false", "c true"]);
    let shown = alone.jobs();
    assert_eq!(shown.len(), 1, "{shown:?}");
    let failures = json!([{ "agent": "claude", "message": why }]);
    assert_eq!(shown[0]["failures"], failures);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_added_while_others_are_filled() {
    let alone = with_agents(&["claude"]).await;
    pack(&alone, "jira");
    let held = alone.fake.hold("claude", "install_copy");
    alone.plugins.check().await.unwrap();
    alone.held_at("claude", "install_copy").await;
    alone.add_agent("codex").await;
    let has_looked = |times: usize| {
        let calls = alone.fake.calls();
        let looks = calls.iter().filter(|call| *call == "codex list").count();
        looks == times && !alone.inner().lock().fill.is_looking
    };
    alone.plugins.fill();
    let once = || has_looked(1);
    alone.until("codex to be looked at", once).await;
    alone.plugins.check().await.unwrap();
    let twice = || has_looked(2);
    alone.until("codex to be looked at again", twice).await;
    held.add_permits(9);
    filled(&alone).await;
    assert_eq!(has(&alone, "codex"), ["jira false"]);
    assert_eq!(has(&alone, "claude"), ["jira false"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_is_missing() {
    let alone = with_agents(&["claude"]).await;
    pack(&alone, "jira");
    put(&alone, "claude", "jira");
    check(&alone).await;
    assert!(alone.jobs().is_empty());
    assert_eq!(alone.fake.calls(), ["claude list"]);
    alone.plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

#[tokio::test]
async fn a_start_puts_it_back() {
    let (mut alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.take(&id, "wiki").await, None);
    for kind in KINDS {
        assert_eq!(alone.switch("wiki", kind, false).await, None);
    }
    let set = alone.set().await;
    for kind in ["claude", "codex"] {
        alone.change_in_agent(kind, "jira", Some(false));
        alone.change_in_agent(kind, "wiki", Some(true));
    }
    alone.change_in_agent("agy", "wiki", Some(true));
    alone.restart().await;
    alone.quiet().await;
    for kind in ["claude", "codex"] {
        assert_eq!(alone.hubs_copies(kind), ["jira on", "wiki off"], "{kind}");
    }
    assert_eq!(alone.hubs_copies("agy"), ["jira on"]);
    assert_eq!(alone.set().await, set);
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn it_is_put_back_while_the_hub_runs() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.switch("jira", "codex", false).await, None);
    let set = alone.set().await;
    alone.change_in_agent("claude", "jira", Some(false));
    alone.change_in_agent("codex", "jira", Some(true));
    alone.time_passes(alone.knobs.sync).await;
    let is_back =
        || alone.hubs_copies("claude") == ["jira on"] && alone.hubs_copies("codex") == ["jira off"];
    alone.until("both", is_back).await;
    assert_eq!(alone.set().await, set);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_was_removed_comes_back() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.take(&id, "wiki").await, None);
    for kind in KINDS {
        assert_eq!(alone.switch("wiki", kind, false).await, None);
        for plugin in ["jira", "wiki"] {
            alone.change_in_agent(kind, plugin, None);
        }
    }
    let set = alone.set().await;
    alone.check_and_rest().await;
    for kind in ["claude", "codex"] {
        assert_eq!(alone.hubs_copies(kind), ["jira on", "wiki off"], "{kind}");
    }
    assert_eq!(alone.hubs_copies("agy"), ["jira on"]);
    assert_eq!(alone.set().await, set);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_old_copy_is_replaced() {
    let alone = Alone::start_three(&KINDS, |_| {}).await;
    pack(&alone, "jira");
    pack(&alone, "wiki");
    alone.fake.put("codex", found("jira", true, false));
    alone.fake.put("codex", found("wiki", true, false));
    alone.fake.put("agy", found("jira", true, true));
    alone.put_setting("codex", "wiki", true).await;
    alone.fake.put("claude", found("jira", true, true));
    alone.put_setting("claude", "wiki", false).await;
    alone.put("claude", "wiki", false);
    alone.check_and_rest().await;
    assert_eq!(alone.hubs_copies("codex"), ["jira off", "wiki on"]);
    assert_eq!(alone.hubs_copies("agy"), ["jira on"]);
    for kind in ["codex", "agy"] {
        for copy in alone.fake.plugins(kind) {
            let packed = Some(alone.marker(&copy.name));
            assert_eq!(copy.packed, packed, "{kind} {}", copy.name);
        }
    }
    let changes = alone.changes();
    let of_claude = changes.iter().filter(|call| call.starts_with("claude"));
    assert_eq!(of_claude.count(), 0, "{changes:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn others_are_left_alone() {
    let mut alone = Alone::start_three(&KINDS, |_| {}).await;
    for plugin in ["jira", "wiki", "both"] {
        pack(&alone, plugin);
        for kind in KINDS {
            alone.put_setting(kind, plugin, true).await;
        }
    }
    let other_hub = Found {
        from_other_hub: true,
        ..own("wiki", Some("alweice-hub-zq81"), "1.0.0", false)
    };
    let beside = own("both", Some("qa"), "1.0.0", false);
    let fake = &alone.fake;
    fake.put("claude", own("jira", Some("qa"), "1.0.0", false));
    fake.put("claude", other_hub);
    fake.put("claude", beside.clone());
    alone.put("claude", "both", false);
    fake.fail("codex", "list", "codex cannot be read");
    alone.put("codex", "jira", false);
    alone.remove_cli("agy");
    let before = KINDS.map(|kind| fake.plugins(kind));
    alone.restart().await;
    alone.quiet().await;
    assert_eq!(alone.changes_in_agents(), ["claude set_on both true"]);
    let [mut claude, codex, agy] = before;
    claude.last_mut().unwrap().enabled = true;
    assert_eq!(alone.fake.plugins("claude"), claude);
    assert!(claude.contains(&beside));
    assert_eq!(alone.fake.plugins("codex"), codex);
    assert_eq!(alone.fake.plugins("agy"), agy);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_cannot_be_put_back_waits() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.fake.fail("claude", "set_on", "claude said no");
    alone.change_in_agent("claude", "jira", Some(false));
    alone.look_and_rest().await;
    let left = ["claude jira on - claude said no"];
    assert_eq!(alone.left_by_plugin().await, left);
    let before = alone.count("claude set_on jira true");
    assert!(before > 0);
    for _ in 0..4 {
        alone.look_and_rest().await;
    }
    assert_eq!(alone.count("claude set_on jira true"), before);
    assert_eq!(alone.left_by_plugin().await, left);
    assert!(alone.set().await.contains(&"claude jira on".to_string()));

    alone.fake.mend("claude", "set_on");
    assert_eq!(alone.settle("claude").await, None);
    assert_eq!(alone.hubs_copies("claude"), ["jira on"]);
    assert_eq!(alone.left_by_plugin().await, [""; 0]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn asks_only_when_something_changed() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let file = alone.home().join("stamp");
    let stamp = |text: &str| {
        std::fs::write(&file, text).unwrap();
        Stamp::of(std::slice::from_ref(&file)).unwrap()
    };
    let asked = || KINDS.map(|kind| alone.count(&format!("{kind} list")));
    alone.fake.set_stamp("claude", stamp("1"));
    alone.fake.set_stamp("codex", stamp("1"));
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.look_and_rest().await;
    let [claude, codex, agy] = asked();
    for _ in 0..4 {
        alone.look_and_rest().await;
    }
    assert_eq!(asked(), [claude, codex, agy + 4]);

    alone.change_in_agent("claude", "jira", Some(false));
    alone.fake.set_stamp("claude", stamp("22"));
    alone.look_and_rest().await;
    assert_eq!(alone.hubs_copies("claude"), ["jira on"]);
    alone.fake.fail("codex", "list", "codex cannot be read");
    alone.fake.set_stamp("codex", stamp("333"));
    let [_, codex, _] = asked();
    for _ in 0..3 {
        alone.look_and_rest().await;
    }
    assert_eq!(asked()[1], codex + 3);
    alone.plugins.shutdown().await;
}
