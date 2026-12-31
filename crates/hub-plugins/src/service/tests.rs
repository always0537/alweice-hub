use hub_base::clock::ManualClock;

use super::*;
use crate::alone::{Alone, MARKET, address_of, update, url_of};
use crate::store;
use crate::testing::{SKILL, offering, own, write};

#[tokio::test]
async fn no_update_or_move_while_its_marketplace_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let plugins = Plugins::start(Settings {
        data_dir: dir.path().to_path_buf(),
        agent_env: None,
        kinds: Kinds::new(hub_agent::adapters::ALL),
        drivers: None,
        db: Db::new(store::open(dir.path()).unwrap()),
        clock: Arc::new(ManualClock::new(1_800_000_000)),
        log: Log::new(dir.path()),
        git: None,
        limit: LIMIT,
        settle_limit: SETTLE_LIMIT,
        sync: SYNC,
        keep: KEEP,
        auto: false,
        publish: Arc::new(|_, _| {}),
        notices: tokio::sync::mpsc::unbounded_channel().0,
    });
    let plugins = plugins.await.unwrap();
    let update = || update("jira", false);
    let to_move = |agents: &[&str]| Task::Move {
        marketplace: "01M".into(),
        plugin: "jira".into(),
        agents: agents.iter().map(|id| id.to_string()).collect(),
        project: None,
        is_far: false,
    };
    let removing = Removing::new(&plugins.0, "01M".into());
    assert_eq!(plugins.enqueue(update()), Err(Refused::NotFound));
    assert_eq!(plugins.enqueue(to_move(&["a"])), Err(Refused::NotFound));
    assert!(plugins.progress().jobs.is_empty());
    drop(removing);
    assert!(plugins.enqueue(update()).is_ok());
    let first = plugins.enqueue(to_move(&["a"])).unwrap();
    assert_ne!(plugins.enqueue(to_move(&["a", "b"])).unwrap(), first);
    assert_eq!(plugins.enqueue(to_move(&["a"])).unwrap(), first);
    let row = |error: Option<&str>| Pending {
        agent: "a".into(),
        plugin: "JIRA".into(),
        is_on: false,
        own: None,
        had_ours: false,
        error: error.map(str::to_string),
    };
    assert!(to_move(&["a"]).settles(&row(Some("no"))));
    assert!(Task::Fill(Vec::new()).settles(&row(None)));
    assert!(!Task::Fill(Vec::new()).settles(&row(Some("no"))));
    plugins.shutdown().await;
}

#[tokio::test]
async fn turned_off_while_it_waits() {
    let alone = Alone::start(&["claude"]).await;
    let both = |text| [("jira", text), ("wiki", text)];
    alone.offer("c1", &both("1")).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    alone.offer("c2", &both("2")).await;
    let busy = alone.busy("jira").await;
    for name in ["jira", "wiki"] {
        alone.plugins.enqueue(update(name, true)).unwrap();
    }
    let off = alone.plugins.set_plugin_auto("jira".into(), false);
    off.await.unwrap();
    busy.add_permits(1);
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    assert!(alone.plugins.progress().jobs.is_empty());

    alone.plugins.enqueue(update("jira", false)).unwrap();
    alone.settled().await;
    assert_eq!(alone.in_store("jira"), "2");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_hubs_own_job_keeps_why_a_move_failed() {
    let alone = Alone::start(&["claude", "codex"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    let to_move = || Task::Move {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agents: vec!["codex".into()],
        project: None,
        is_far: false,
    };
    let settle = |is_auto| Task::Settle {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agent: "codex".into(),
        is_auto,
    };
    let failed = || -> Vec<String> {
        let jobs = json!(plugins.progress().jobs);
        let failed = jobs.as_array().unwrap().iter();
        let failed = failed.filter(|job| job["state"] == "failed");
        failed
            .map(|job| job["kind"].as_str().unwrap().to_string())
            .collect()
    };
    let run = async |task| {
        plugins.enqueue(task).unwrap();
        alone.settled().await;
    };
    let fail_to_move = async || {
        if fake.plugins("codex").iter().all(|plugin| plugin.ours) {
            fake.put("codex", own("jira", Some("qa"), "0.5.0", true));
        }
        fake.fail("codex", "remove_own", "no");
        run(to_move()).await;
        assert_eq!(failed(), ["move"]);
        fake.mend("codex", "remove_own");
    };
    for task in [update("jira", true), settle(true)] {
        fail_to_move().await;
        run(task).await;
        assert_eq!(failed(), ["move"]);
    }
    for task in [update("jira", false), settle(false)] {
        fail_to_move().await;
        run(task).await;
        assert!(failed().is_empty());
    }

    fail_to_move().await;
    let off = Task::Switch {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agent: "claude".into(),
        on: false,
    };
    fake.fail("claude", "turn_off", "no");
    run(off).await;
    assert_eq!(failed(), ["move", "turn_off"]);
    run(update("jira", true)).await;
    assert_eq!(failed(), ["move"]);

    let busy = alone.busy("jira").await;
    let id = plugins.enqueue(update("jira", true)).unwrap();
    assert_eq!(failed(), ["move"]);
    assert_eq!(plugins.enqueue(update("jira", false)).unwrap(), id);
    assert!(failed().is_empty());
    fake.mend("claude", "turn_off");
    busy.add_permits(9);
    alone.settled().await;
    plugins.shutdown().await;
}

#[tokio::test]
async fn a_start_cleans_up() {
    let mut alone = Alone::start(&["claude"]).await;
    alone.offer("c1", &[("jira", "1"), ("wiki", "1")]).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    let inner = alone.inner();
    let (kept, work, markets) = (inner.store(), inner.work(), inner.marketplaces());
    let index = kept.join(".claude-plugin").join("marketplace.json");
    let whole = fs::read(&index).unwrap();
    alone.plugins.shutdown().await;
    fs::rename(kept.join("plugins/jira"), kept.join(".old-jira")).unwrap();
    write(&kept, ".old-wiki/skills/a/SKILL.md", "old");
    write(&kept, ".tmp-1/x", "");
    write(&work, "01OLD/new/x", "");
    write(&markets, "01NOROW/x", "");
    fs::remove_file(&index).unwrap();

    alone.restart().await;
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "1"]);
    assert_eq!(fs::read(&index).unwrap(), whole);
    let left = |folder: &Path| fs::read_dir(folder).map_or(0, Iterator::count);
    assert_eq!([left(&kept), left(&work), left(&markets)], [2, 0, 1]);
    assert!(markets.join(MARKET).is_dir());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn jobs_run_one_at_a_time() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let (missing, two) = (url_of("none"), url_of("two"));
    alone.publish("two", &offering("two", &[]));
    let held = alone.git.hold(&missing);
    let add = |url: &str| alone.begin(alone.plugins.add(address_of(url)));
    let states = || -> Vec<(String, String)> {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let jobs = alone.jobs();
        jobs.iter()
            .map(|job| (text(&job["id"]), text(&job["state"])))
            .collect()
    };
    let first = add(&missing).await;
    assert_eq!(add(&missing).await, first);
    let second = add(&two).await;
    assert_eq!(add(&format!("{two}/")).await, second);
    assert_ne!(first, second);
    assert_eq!(
        states(),
        [
            (first.clone(), "running".to_string()),
            (second.clone(), "waiting".to_string())
        ]
    );
    assert_eq!(alone.job(&second).unwrap()["step"], Value::Null);
    alone.downloading(&missing).await;
    assert_eq!(alone.git.downloads(&two), 0);
    held.add_permits(1);
    assert_eq!(alone.end_of(&second).await, None);
    assert_eq!(states(), [(first, "failed".to_string())]);
    let marketplaces = alone.list().await["marketplaces"].clone();
    assert_eq!(marketplaces.as_array().unwrap().len(), 1);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_job_that_times_out_lets_the_next_one_run() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let [one, two] = ["one", "two"].map(|name| {
        alone.publish(name, &offering(name, &[]));
        url_of(name)
    });
    alone.git.hold(&one);
    let first = alone.begin(alone.plugins.add(address_of(&one))).await;
    let second = alone.begin(alone.plugins.add(address_of(&two))).await;
    alone.downloading(&one).await;
    alone.time_passes(LIMIT).await;
    let failed = alone.end_of(&first).await.unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    assert_eq!(alone.end_of(&second).await, None);
    let listed = alone.list().await;
    assert_eq!(listed["marketplaces"][0]["name"], "two");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn events_name_nothing() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let (repo, missing) = (url_of("repo-Zq81"), url_of("none-Yt52"));
    alone.publish("repo-Zq81", &offering("market-Jm27", &[]));
    let held = alone.git.hold(&repo);
    let first = alone.begin(alone.plugins.add(address_of(&repo))).await;
    let second = alone.begin(alone.plugins.add(address_of(&missing))).await;
    held.add_permits(1);
    assert_eq!(alone.end_of(&first).await, None);
    let failed = alone.end_of(&second).await.unwrap();
    let message = failed["error"]["message"].as_str().unwrap();
    assert!(message.contains("Yt52"), "{message}");
    let (no, yes) = (json!({ "done": false }), json!({ "done": true }));
    let told = alone.take_events();
    assert_eq!(told, [&no, &no, &yes, &no, &yes].map(Value::clone));
    let log = alone.log();
    assert!(log.contains(&second), "{log}");
    for name in ["Zq81", "Yt52"] {
        assert!(!log.contains(name), "{name} in {log}");
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_failure_is_kept_for_a_while() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let missing = || alone.plugins.add(address_of(&url_of("none")));
    let first = alone.ended(missing()).await.unwrap();
    let again = alone.ended(missing()).await.unwrap();
    assert_ne!(again["id"], first["id"]);
    assert_eq!(alone.jobs(), std::slice::from_ref(&again));
    alone.time_passes(KEEP / 2).await;
    assert_eq!(alone.jobs(), [again]);
    alone.time_passes(KEEP / 2).await;
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

#[tokio::test]
async fn a_press_is_not_undone() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let look = async || {
        for _ in 0..3 {
            alone.look_around().await;
        }
    };
    let press = |on| alone.plugins.switch("jira".into(), "claude".into(), on);
    assert_eq!(alone.take(&id, "jira").await, None);
    let held = alone.fake.hold("claude", "turn_off");
    let pressed = alone.begin(press(false)).await;
    alone.held_at("claude", "turn_off").await;
    look().await;
    held.add_permits(9);
    assert_eq!(alone.end_of(&pressed).await, None);
    look().await;
    alone.quiet().await;
    assert_eq!(alone.hubs_copies("claude"), ["jira off"]);
    assert!(alone.set().await.contains(&"claude jira off".to_string()));

    let held = alone.fake.hold("claude", "set_on");
    alone.change_in_agent("claude", "jira", Some(true));
    alone.look_around().await;
    alone.held_at("claude", "set_on").await;
    let pressed = alone.begin(press(true)).await;
    held.add_permits(99);
    assert_eq!(alone.end_of(&pressed).await, None);
    look().await;
    alone.quiet().await;
    assert_eq!(alone.hubs_copies("claude"), ["jira on"]);
    assert!(alone.set().await.contains(&"claude jira on".to_string()));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_else_changes_one_that_is_going() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    assert_eq!(alone.take(&id, "jira").await, None);
    let newer = format!("{SKILL}newer");
    let files = [("jira/skills/a/SKILL.md", &*newer)];
    alone.git.commit(&url_of("qa"), &files);
    alone.refresh_and_rest(&id).await;
    fake.put("claude", own("jira", Some("qa"), "1.0.0", true));
    let requests = async || {
        let jira = || "jira".to_string();
        let agents = vec!["claude".to_string()];
        [
            plugins.switch(jira(), "claude".into(), false).await,
            plugins.switch(jira(), "agy".into(), true).await,
            plugins.update(jira()).await,
            plugins.settle(jira(), "codex".into()).await,
            plugins.move_to_hub(id.clone(), jira(), agents, None).await,
        ]
    };

    let held = fake.hold("claude", "turn_on");
    let other = alone
        .begin(plugins.install(id.clone(), "wiki".into()))
        .await;
    alone.held_at("claude", "turn_on").await;
    let waiting = requests().await.map(Result::unwrap);
    fake.fail("codex", "remove", "codex said no");
    let of_jira = |set: Vec<String>| -> Vec<String> {
        set.into_iter().filter(|row| row.contains("jira")).collect()
    };
    let set = of_jira(alone.set().await);
    assert_eq!(set.len(), 3);
    let before = alone.changes().len();
    let marker = alone.marker("jira");
    let removing = alone.begin(plugins.uninstall("jira".into())).await;
    held.add_permits(9);
    assert_eq!(alone.end_of(&other).await, None);
    assert!(alone.end_of(&removing).await.is_some());
    let refused = json!({ "code": "PLUGIN_REMOVING", "message": "This plugin is being removed." });
    for id in waiting {
        let failed = alone.end_of(&id).await.unwrap();
        assert_eq!(failed["error"], refused);
    }

    let jobs = alone.jobs();
    for refused in requests().await {
        assert_eq!(refused, Err(Refused::Removing));
    }
    assert_eq!(alone.jobs(), jobs);
    let removals = ["agy remove jira", "claude remove jira", "codex remove jira"];
    assert_eq!(of_jira(alone.changes().split_off(before)), removals);
    assert_eq!(of_jira(alone.set().await), set);
    assert!(alone.pending().await.is_empty());
    assert_eq!(alone.marker("jira"), marker);
    alone.plugins.shutdown().await;
}
