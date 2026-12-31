use super::*;
use crate::alone::{Alone, MARKET, update, url_of};
use crate::testing::{SKILL, offering, own, row, sh, states, write};

fn is_the_hubs(alone: &Alone, name: &str) -> bool {
    let tasks = alone.inner().lock().unfinished_tasks();
    let of_it = tasks.iter().find_map(|task| match task {
        Task::Update {
            plugin, is_auto, ..
        } if plugin == name => Some(*is_auto),
        _ => None,
    });
    of_it.expect("no update")
}

#[tokio::test]
async fn the_users_takes_the_place_of_a_waiting_one() {
    let alone = Alone::start(&["claude", "codex"]).await;
    let both = |text| [("jira", text), ("wiki", text)];
    alone.offer("c1", &both("1")).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    alone.offer("c2", &both("2")).await;
    let plugins = &alone.plugins;

    let busy = alone.busy("jira").await;
    let jira = plugins.enqueue(update("jira", true)).unwrap();
    let wiki = plugins.enqueue(update("wiki", true)).unwrap();
    assert!(is_the_hubs(&alone, "jira") && is_the_hubs(&alone, "wiki"));
    assert_eq!(plugins.update("JIRA".into()).await.unwrap(), jira);
    assert!(!is_the_hubs(&alone, "jira"));
    assert_eq!(plugins.enqueue(update("wiki", false)).unwrap(), wiki);
    assert!(!is_the_hubs(&alone, "wiki"));
    assert_eq!(plugins.enqueue(update("jira", true)).unwrap(), jira);
    assert!(!is_the_hubs(&alone, "jira"));
    busy.add_permits(1);
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["2", "2"]);

    for is_auto in [true, false] {
        let text = if is_auto { "3" } else { "4" };
        alone.offer(text, &both(text)).await;
        let held = alone.fake.hold("codex", "install_copy");
        let id = plugins.enqueue(update("jira", is_auto)).unwrap();
        let has_begun = || alone.fake.has_waited("codex", "install_copy");
        alone.until("the update", has_begun).await;
        assert_eq!(plugins.update("jira".into()).await.unwrap(), id);
        assert_eq!(plugins.enqueue(update("jira", true)).unwrap(), id);
        assert_eq!(is_the_hubs(&alone, "jira"), is_auto);
        held.add_permits(9);
        alone.settled().await;
        assert_eq!(alone.in_store("jira"), text);
    }

    let names = |looked: Vec<Looked>| -> Vec<String> {
        looked.into_iter().map(|looked| looked.plugin).collect()
    };
    let job_of = |name: &str| {
        let of_it = |job: &Value| job["plugin"] == name && job["kind"] == "update";
        let jobs = json!(plugins.progress());
        let jobs = jobs["jobs"].as_array().unwrap().iter();
        jobs.filter(|job| of_it(job)).count() == 1
    };
    alone.offer("5", &both("5")).await;
    let busy = alone.busy("jira").await;
    plugins.update("jira".into()).await.unwrap();
    ask(&alone);
    alone.until("the jobs", || job_of("wiki")).await;
    busy.add_permits(9);
    alone.fake.hold("codex", "install_copy").add_permits(99);
    assert_eq!(names(looked(&alone).await), ["wiki"]);
    alone.offer("6", &both("6")).await;
    let busy = alone.busy("jira").await;
    ask(&alone);
    alone
        .until("the jobs", || job_of("jira") && job_of("wiki"))
        .await;
    plugins.update("jira".into()).await.unwrap();
    busy.add_permits(9);
    assert_eq!(names(looked(&alone).await), ["wiki"]);
    alone.settled().await;
    for (text, expected) in [("7", &["jira", "wiki"][..]), ("8", &["wiki"])] {
        alone.offer(text, &both(text)).await;
        let held = alone.fake.hold("codex", "list");
        let is_the_users = expected.len() == 1;
        match is_the_users {
            true => drop(plugins.update("jira".into()).await.unwrap()),
            false => ask(&alone),
        }
        let has_begun = || alone.fake.has_waited("codex", "list");
        alone.until("the update", has_begun).await;
        assert_ne!(alone.in_store("jira"), text);
        match is_the_users {
            true => ask(&alone),
            false => drop(plugins.update("jira".into()).await.unwrap()),
        }
        alone.until("the jobs", || job_of("wiki")).await;
        held.add_permits(99);
        assert_eq!(names(looked(&alone).await), expected);
        assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], [text; 2]);
    }
    plugins.shutdown().await;
}

fn ask(alone: &Alone) {
    look(alone.inner(), &mut alone.inner().lock(), Found::default());
}

async fn looked(alone: &Alone) -> Vec<Looked> {
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the end of the look", is_idle).await;
    let last = alone.inner().lock().auto.last.take();
    last.expect("nothing was handed over").1
}

fn found(id: &str) -> Found {
    let mut found = Found::default();
    found.fail(NotChecked {
        marketplace: id.to_string(),
        plugin: None,
        why: Failure::new("DOWNLOAD_FAILED", "x"),
    });
    found
}

fn told(alone: &Alone) -> Option<Vec<String>> {
    let held = alone.inner().lock();
    let failed = held.auto.last.as_ref()?.0.failed.iter();
    Some(failed.map(|not| not.marketplace.clone()).collect())
}

#[tokio::test]
async fn asked_again_while_it_goes_on() {
    let alone = Alone::start(&["claude", "codex"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    let ask = |id| look(alone.inner(), &mut alone.inner().lock(), found(id));
    let held = alone.fake.hold("codex", "install_copy");
    let begun = || alone.fake.has_waited("codex", "install_copy");

    alone.offer("c2", &[("jira", "2")]).await;
    ask("one");
    alone.until("the first update", begun).await;
    assert_eq!(alone.in_store("jira"), "2");
    alone.offer("c3", &[("jira", "3")]).await;
    ask("two");
    ask("three");
    assert_eq!(told(&alone), None);

    held.add_permits(1);
    alone
        .until("the second update", || alone.in_store("jira") == "3")
        .await;
    assert_eq!(told(&alone).unwrap(), ["one"]);
    held.add_permits(1);
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the last look", is_idle).await;
    assert_eq!(told(&alone).unwrap(), ["two", "three"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_look_that_fails_loses_nothing() {
    let alone = Alone::start(&["claude"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    let ask = |id| look(alone.inner(), &mut alone.inner().lock(), found(id));
    let is_idle = || alone.inner().lock().auto.is_idle();
    let rename = |sql: &'static str| alone.inner().settings.db.call(move |c| c.execute(sql, []));

    rename("ALTER TABLE plugin_auto RENAME TO away")
        .await
        .unwrap();
    ask("one");
    alone.until("the look", is_idle).await;
    assert_eq!(told(&alone), None);
    rename("ALTER TABLE away RENAME TO plugin_auto")
        .await
        .unwrap();
    ask("two");
    alone.until("the look", is_idle).await;
    assert_eq!(told(&alone).unwrap(), ["one", "two"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn does_not_finish_a_move_that_began_meanwhile() {
    let alone = Alone::start(&["claude", "codex"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    alone
        .fake
        .put("codex", own("jira", Some("qa"), "0.5.0", true));
    let db = &alone.inner().settings.db;
    let run = |sql: &'static str| db.call(move |c| c.execute(sql, []));
    let failed = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                  VALUES ('codex', 'jira', 1, NULL, 1, 'no')";
    run(failed).await.unwrap();
    let settle = |is_auto| Task::Settle {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agent: "codex".into(),
        is_auto,
    };
    let has_own = || alone.fake.plugins("codex").iter().any(|p| !p.ours);

    let busy = alone.busy("jira").await;
    ask(&alone);
    let is_waiting = || {
        let tasks = alone.inner().lock().unfinished_tasks();
        tasks.iter().any(|task| matches!(task, Task::Settle { .. }))
    };
    alone.until("the job", is_waiting).await;
    run("UPDATE plugin_pending SET own = 'qa'").await.unwrap();
    busy.add_permits(9);
    alone.settled().await;
    assert!(has_own());
    let left = db.call(|c| pending::all(c)).await.unwrap();
    assert_eq!(left[0].error.as_deref(), Some("no"));

    let busy = alone.busy("jira").await;
    let id = alone.plugins.enqueue(settle(true)).unwrap();
    assert_eq!(alone.plugins.enqueue(settle(false)).unwrap(), id);
    busy.add_permits(9);
    alone.settled().await;
    assert!(!has_own());
    assert!(db.call(|c| pending::all(c)).await.unwrap().is_empty());
    alone.plugins.shutdown().await;
}

fn checked(content: &str) -> Value {
    json!({
        "extras": [], "version": null, "skills": 1, "mcp": {}, "claudeOnlyText": false,
        "content": content, "commit": "f", "entry": "x",
    })
}

async fn look_and_wait(alone: &Alone) -> usize {
    let done = || {
        let events = alone.events.lock().unwrap();
        let is_done = |event: &&Value| **event == json!({ "done": true });
        events.iter().filter(is_done).count()
    };
    let before = done();
    ask(alone);
    looked(alone).await;
    done() - before
}

async fn why_not(alone: &Alone) -> Option<Value> {
    let db = &alone.inner().settings.db;
    let mut errors = db.call(|c| errors(c)).await.unwrap();
    errors.pop().map(|(_, error)| error["code"].clone())
}

#[tokio::test]
async fn the_pages_are_told_when_it_is_written() {
    let alone = Alone::start(&["claude"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    alone.offer_far("c2", "jira", Some(checked("other"))).await;
    assert_eq!(look_and_wait(&alone).await, 2);
    assert_eq!(why_not(&alone).await, Some(json!("DOWNLOAD_FAILED")));
    assert_eq!(look_and_wait(&alone).await, 1);
    alone.offer_far("c3", "jira", None).await;
    assert_eq!(look_and_wait(&alone).await, 0);
    assert_eq!(why_not(&alone).await, Some(json!("DOWNLOAD_FAILED")));
    alone.offer("c4", &[("jira", "1")]).await;
    assert_eq!(look_and_wait(&alone).await, 1);
    assert_eq!(why_not(&alone).await, None);

    alone.offer_far("c5", "jira", Some(checked("other"))).await;
    let off = "INSERT OR REPLACE INTO plugin_auto (plugin, is_on) VALUES ('jira', 0)";
    let not = Store::NotReplaced {
        why: Failure::new("IN_USE", "x"),
        content: None,
    };
    let db = &alone.inner().settings.db;
    let kept = db.call(move |c| {
        c.execute(off, [])?;
        keep_error(c, "jira", &not)
    });
    assert!(!kept.await.unwrap());
    assert_eq!(why_not(&alone).await, None);
    alone.plugins.shutdown().await;
}

async fn look_at_one(alone: &Alone) -> Looked {
    ask(alone);
    let mut all = looked(alone).await;
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn make_far(alone: &Alone, text: &str) {
    let far = alone.far();
    if !far.exists() {
        std::fs::create_dir(&far).unwrap();
        sh(&far, &["init", "-q", "-b", "main"]);
    }
    write(&far, "skills/a/SKILL.md", SKILL);
    write(&far, "agents/x.md", text);
    sh(&far, &["add", "--all"]);
    sh(&far, &["commit", "-q", "--no-verify", "-m", "x"]);
}

#[tokio::test]
async fn what_a_batch_tells() {
    let alone = Alone::start(&["claude", "codex"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    let looked_at = |store, behind| Looked {
        plugin: "jira".into(),
        store,
        behind,
    };
    assert_eq!(look_at_one(&alone).await, looked_at(Store::Same, vec![]));

    alone.offer("c2", &[("jira", "2")]).await;
    alone.fake.fail("codex", "install_copy", "codex said no");
    let row = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
               VALUES ('claude', 'jira', 1, 'qa', 1, 'busy')";
    let db = &alone.inner().settings.db;
    db.call(move |c| c.execute(row, [])).await.unwrap();
    let behind = || {
        vec![Behind {
            agent: "codex".into(),
            name: "CODEX".into(),
            why: "codex said no".into(),
        }]
    };
    let one = look_at_one(&alone).await;
    assert_eq!(alone.in_store("jira"), "2");
    assert_eq!(one, looked_at(Store::Replaced, behind()));
    let untried = "UPDATE plugin_pending SET error = NULL WHERE agent_id = 'claude'";
    db.call(move |c| c.execute(untried, [])).await.unwrap();
    assert_eq!(look_at_one(&alone).await, looked_at(Store::Same, behind()));

    alone.offer_far("c3", "jira", None).await;
    alone.fake.mend("codex", "install_copy");
    assert_eq!(look_at_one(&alone).await, looked_at(Store::Unknown, vec![]));

    alone.offer_far("c4", "jira", Some(checked("other"))).await;
    let Store::NotReplaced { why, content } = look_at_one(&alone).await.store else {
        panic!("another one");
    };
    assert_eq!(why.code, "DOWNLOAD_FAILED");
    assert_eq!(content.as_deref(), Some("other"));

    make_far(&alone, "x");
    let by_the_job = look_at_one(&alone).await;
    let Store::CantInstall {
        blocked, extras, ..
    } = &by_the_job.store
    else {
        panic!("{by_the_job:?}");
    };
    assert_eq!(
        (blocked, &extras[..]),
        (&Install::Extras, &["agents".to_string()][..])
    );
    assert_eq!(why_not(&alone).await, None);
    assert_eq!(look_at_one(&alone).await, by_the_job);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_a_batch_does_not_tell() {
    let alone = Alone::start(&["claude", "codex"]).await;
    let names = ["docs", "jira", "mail", "wiki"];
    let all = |text| names.map(|name| (name, text));
    alone.offer("c1", &all("1")).await;
    for name in names {
        alone.install(name).await;
    }
    alone
        .offer(
            "c2",
            &[("docs", "2"), ("jira", "2"), ("mail", "1"), ("wiki", "1")],
        )
        .await;
    let held = alone.fake.hold("codex", "install_copy");
    ask(&alone);
    let has_begun = || alone.fake.has_waited("codex", "install_copy");
    alone.until("the first update", has_begun).await;
    let off = alone.plugins.set_plugin_auto("jira".into(), false);
    off.await.unwrap();
    std::fs::remove_dir_all(alone.inner().store().join("plugins/mail")).unwrap();
    let db = &alone.inner().settings.db;
    db.call(|c| removals::mark(c, "wiki")).await.unwrap();
    held.add_permits(9);
    let told = looked(&alone).await;
    let told: Vec<&str> = told.iter().map(|looked| &*looked.plugin).collect();
    assert_eq!(told, ["docs"]);
    assert_eq!([alone.in_store("docs"), alone.in_store("jira")], ["2", "1"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_cannot_be_installed_is_told_apart() {
    async fn id(alone: &Alone) -> (String, Vec<String>) {
        match look_at_one(alone).await.store {
            Store::CantInstall { id, extras, .. } => (id, extras),
            store => panic!("{store:?}"),
        }
    }
    let mut alone = Alone::start(&["claude"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    alone.write("jira/agents/x.md", "x");
    alone.offer("c2", &[("jira", "2")]).await;
    let first = id(&alone).await;
    alone.restart().await;
    assert_eq!(id(&alone).await, first);
    alone.offer("c3", &[("jira", "2")]).await;
    assert_eq!(id(&alone).await, first);
    alone.offer("c4", &[("jira", "3")]).await;
    let other = id(&alone).await;
    assert_eq!(other.1, first.1);
    assert_ne!(other.0, first.0);
    alone.write("jira/hooks/hooks.json", "{}");
    alone.offer("c5", &[("jira", "3")]).await;
    let more = id(&alone).await;
    assert_eq!(more.1.len(), 2);
    assert_ne!(more.0, other.0);

    make_far(&alone, "x");
    alone.offer_far("c6", "jira", Some(checked("other"))).await;
    let far = id(&alone).await;
    alone.restart().await;
    assert_eq!(id(&alone).await, far);
    alone.offer_far("c7", "jira", Some(checked("other"))).await;
    assert_eq!(id(&alone).await, far);
    make_far(&alone, "y");
    alone.offer_far("c8", "jira", Some(checked("other"))).await;
    let changed = id(&alone).await;
    assert_eq!(changed.1, far.1);
    assert_ne!(changed.0, far.0);
    let kept = alone.inner().settings.db.call(|c| {
        let sql = "SELECT result FROM plugin_checks";
        c.query_row(sql, [], |r| r.get::<_, String>(0))
    });
    let kept: Value = serde_json::from_str(&kept.await.unwrap()).unwrap();
    assert_eq!(kept["content"], Value::Null);
    assert!(kept["blockedContent"].is_string());

    let mut old = checked("other");
    (old["extras"], old["content"]) = (json!(["agents"]), Value::Null);
    alone.offer_far("c9", "jira", Some(old)).await;
    assert_eq!(id(&alone).await.1, ["agents"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn tries_the_agents_when_the_store_stays() {
    let alone = Alone::start(&["claude", "codex"]).await;
    alone.offer("c1", &[("jira", "1"), ("wiki", "1")]).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    fake.fail("codex", "install_copy", "no");
    alone.offer("c2", &[("jira", "2"), ("wiki", "1")]).await;
    ask(&alone);
    looked(&alone).await;
    let is_behind = || {
        let packed = Marker::read(&alone.inner().store().join("plugins/jira"));
        let copies = fake.plugins("codex");
        copies
            .iter()
            .any(|p| p.name == "jira" && p.packed != packed)
    };
    assert!(alone.in_store("jira") == "2" && is_behind());
    let of_jira = |looked: Vec<Looked>| -> Vec<String> {
        let mut all = looked.into_iter();
        let jira = all.find(|looked| looked.plugin == "jira").unwrap();
        let Store::NotReplaced { why, .. } = jira.store else {
            panic!("{:?}", jira.store);
        };
        assert_eq!(why.code, "DOWNLOAD_FAILED");
        jira.behind.into_iter().map(|behind| behind.why).collect()
    };
    alone.offer_far("c3", "jira", Some(checked("other"))).await;
    fake.fail("codex", "install_copy", "still no");
    ask(&alone);
    assert_eq!(of_jira(looked(&alone).await), ["still no"]);
    let jobs = json!(plugins.progress());
    let kinds = jobs["jobs"].as_array().unwrap().iter();
    let kinds: Vec<&Value> = kinds.map(|job| &job["kind"]).collect();
    assert_eq!(kinds, ["update", "settle"]);

    fake.mend("codex", "install_copy");
    let busy = alone.busy("wiki").await;
    ask(&alone);
    let is_waiting = |of: fn(&Task) -> bool| {
        let tasks = alone.inner().lock().unfinished_tasks();
        tasks.iter().any(of)
    };
    let update = || is_waiting(|task| matches!(task, Task::Update { .. }));
    alone.until("the update", update).await;
    let held = fake.hold("codex", "turn_off");
    let off = Task::Switch {
        marketplace: MARKET.into(),
        plugin: "wiki".into(),
        agent: "codex".into(),
        on: false,
    };
    plugins.enqueue(off).unwrap();
    busy.add_permits(9);
    let settle = || is_waiting(|task| matches!(task, Task::Settle { .. }));
    alone.until("the agent's turn", settle).await;
    let the_users = Task::Settle {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agent: "codex".into(),
        is_auto: false,
    };
    plugins.enqueue(the_users).unwrap();
    assert!(is_behind());
    held.add_permits(9);
    assert_eq!(of_jira(looked(&alone).await), [""; 0]);
    assert!(!is_behind());
    plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const HOUR: i64 = 60 * 60;
const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

async fn by_itself() -> (Alone, String) {
    Alone::with_two_installed(&KINDS, |knobs| knobs.auto = true).await
}

async fn field(alone: &Alone, plugin: &str, key: &str) -> Value {
    row(&alone.list().await, plugin)[key].clone()
}

async fn switches(alone: &Alone) -> [Value; 3] {
    let listed = alone.list().await;
    let of_plugin = |name| row(&listed, name)["autoUpdate"].clone();
    let of_marketplace = listed["marketplaces"][0]["autoUpdate"].clone();
    [of_marketplace, of_plugin("jira"), of_plugin("wiki")]
}

async fn count_switches(alone: &Alone) -> i64 {
    let sql = "SELECT count(*) FROM plugin_auto";
    alone.db(|c| c.query_row(sql, [], |r| r.get(0))).await
}

#[tokio::test]
async fn switches_stay_as_they_are_set() {
    let (mut alone, one) = by_itself().await;
    alone.add("two", &offering("two", &[]), &[]).await;
    let of_two = async |alone: &Alone| alone.list().await["marketplaces"][1]["autoUpdate"].clone();
    assert_eq!(switches(&alone).await, [true, true, true]);
    assert_eq!(of_two(&alone).await, true);

    alone.set_marketplace_auto(&one, false).await;
    alone.set_auto("JIRA", false).await;
    for _ in 0..2 {
        assert_eq!(switches(&alone).await, [false, false, true]);
        assert_eq!(of_two(&alone).await, true);
        alone.restart().await;
    }

    alone.set_marketplace_auto(&one, true).await;
    alone.set_auto("jira", true).await;
    assert_eq!(switches(&alone).await, [true, true, true]);
    assert_eq!(of_two(&alone).await, true);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_same_switch_again_does_nothing() {
    let (alone, id) = by_itself().await;
    let changed = [json!({ "done": true })];
    for on in [false, true] {
        alone.quiet().await;
        alone.take_events();
        alone.set_marketplace_auto(&id, on).await;
        alone.set_marketplace_auto(&id, on).await;
        alone.quiet().await;
        assert_eq!(alone.take_events(), changed, "the marketplace {on}");
        alone.set_auto("jira", on).await;
        alone.set_auto("jira", on).await;
        alone.quiet().await;
        assert_eq!(alone.take_events(), changed, "the plugin {on}");
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn installing_again_turns_it_on() {
    let (alone, id) = by_itself().await;
    alone.set_auto("jira", false).await;
    assert_eq!(count_switches(&alone).await, 1);
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(count_switches(&alone).await, 0);
    assert_eq!(field(&alone, "jira", "autoUpdate").await, Value::Null);
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(field(&alone, "jira", "autoUpdate").await, true);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn moving_one_to_the_hub_turns_it_on() {
    let configure = |knobs: &mut crate::alone::Knobs| knobs.auto = true;
    let (alone, id) = Alone::with_two_offered(&KINDS, configure).await;
    let off = "INSERT INTO plugin_auto (plugin, is_on) VALUES ('JIRA', 0)";
    alone.db(|c| c.execute(off, [])).await;
    let theirs = own("jira", Some("qa"), "1.0.0", true);
    alone.fake.put("claude", theirs);
    assert_eq!(alone.move_in(&id, "jira", &["claude"]).await, None);
    assert_eq!(field(&alone, "jira", "autoUpdate").await, true);
    alone.plugins.shutdown().await;
}

async fn all_have(alone: &Alone, version: &str) {
    alone.quiet().await;
    let listed = alone.list().await;
    for name in ["jira", "wiki"] {
        assert_eq!(alone.in_store(name), version);
        assert_eq!(alone.copy("codex", name), Some((true, true)));
        assert_eq!(alone.copy("agy", name), Some((true, true)));
        assert_eq!(states(&listed, name), ["on", "on", "on"]);
        let row = row(&listed, name);
        assert_eq!(row["update"], Value::Null);
        assert_eq!(row["version"], format!("{version}.0.0"));
    }
    assert!(alone.jobs().is_empty());
}

#[tokio::test]
async fn a_newer_one_is_taken_by_itself() {
    let (alone, id) = by_itself().await;
    alone.commit_two("2", &[]);
    let held = alone.fake.hold("codex", "install_copy");
    assert_eq!(alone.refresh(&id).await, None);
    alone.held_at("codex", "install_copy").await;
    assert_eq!(alone.kinds_of_jobs(), ["update jira", "update wiki"]);
    held.add_permits(99);
    all_have(&alone, "2").await;

    alone.commit_two("3", &[]);
    alone.later(HOUR).await;
    all_have(&alone, "3").await;

    alone.set_marketplace_auto(&id, false).await;
    alone.commit_two("4", &[]);
    assert_eq!(alone.refresh(&id).await, None);
    all_have(&alone, "4").await;
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn turning_it_on_updates_at_once() {
    let (alone, id) = by_itself().await;
    alone.set_auto("jira", false).await;
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    alone.set_auto("jira", true).await;
    alone.quiet().await;
    assert_eq!(alone.in_store("jira"), "2");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_was_off_stays_off() {
    let (alone, id) = by_itself().await;
    assert_eq!(alone.switch("jira", "claude", false).await, None);
    assert_eq!(alone.switch("jira", "codex", false).await, None);
    let in_project = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                      VALUES ('claude', 'p', 'jira', 1), ('codex', 'p', 'jira', 1),
                             ('agy', 'p', 'jira', 0)";
    alone.db(|c| c.execute(in_project, [])).await;
    let in_projects = async || {
        let sql = "SELECT group_concat(kind || project_key || plugin || is_on, ' ')
                   FROM (SELECT * FROM project_switches ORDER BY kind)";
        alone
            .db(|c| c.query_row(sql, [], |r| r.get::<_, String>(0)))
            .await
    };
    let before = in_projects().await;
    alone.commit_two("2", &[("wiki/.mcp.json", MCP)]);
    alone.fake.cannot_use("codex", "odd");
    alone.refresh_and_rest(&id).await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["2", "2"]);
    let listed = alone.list().await;
    assert_eq!(states(&listed, "jira"), ["on", "off", "off"]);
    assert_eq!(alone.copy("codex", "jira"), Some((true, false)));
    assert_eq!(in_projects().await, before);

    assert_eq!(states(&listed, "wiki"), ["on", "on", "cant_use"]);
    assert_eq!(alone.copy("codex", "wiki"), Some((true, false)));
    assert_eq!(alone.copy("agy", "wiki"), Some((true, true)));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn more_servers_are_fine_and_hooks_are_not() {
    let (alone, id) = by_itself().await;
    let before = alone.fake.calls().len();
    let more = [("wiki/.mcp.json", MCP), ("jira/hooks/hooks.json", "{}")];
    alone.commit_two("2", &more);
    alone.refresh_and_rest(&id).await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    assert_eq!(field(&alone, "wiki", "mcpServers").await, 1);
    let update = field(&alone, "jira", "update").await;
    assert_eq!(update["blocked"], "extras");
    assert!(alone.jobs().is_empty());
    let calls = alone.fake.calls().split_off(before);
    assert!(!calls.iter().any(|call| call.contains("jira")), "{calls:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_is_going_is_left_alone() {
    let (alone, id) = by_itself().await;
    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("jira").await.is_some());
    alone.leave("codex", "jira", true, None).await;
    let before = alone.fake.calls().len();
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    assert_eq!(alone.kinds_of_jobs(), ["remove jira"]);
    let calls = alone.fake.calls().split_off(before);
    assert!(!calls.iter().any(|call| call.contains("jira")), "{calls:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_goes_on_by_itself_when_off() {
    let (alone, id) = Alone::with_two_installed(&KINDS, |_| {}).await;
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    alone.later(HOUR).await;
    for _ in 0..3 {
        alone.look_and_rest().await;
    }
    for name in ["jira", "wiki"] {
        assert_eq!(alone.in_store(name), "1");
        let update = field(&alone, name, "update").await;
        assert_eq!(update["version"], "2.0.0");
    }
    assert_eq!(alone.update("wiki").await, None);
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    alone.plugins.shutdown().await;
}

async fn is_tried_in_an_hour(alone: &Alone, method: &str) {
    let calls = || {
        let calls = alone.fake.calls().into_iter();
        let is_try = |call: &String| call.starts_with("codex install_copy ");
        calls.filter(is_try).count()
    };
    let (before, left) = (calls(), alone.left().await);
    alone.clock.advance(HOUR - 1);
    for _ in 0..3 {
        alone.look_and_rest().await;
    }
    assert_eq!(calls(), before);
    assert_eq!(alone.left().await, left);
    alone.fake.mend("codex", method);
    alone.later(1).await;
    assert_eq!(alone.left().await, [""; 0]);
}

const CODEX_LEFT: [&str; 2] = ["codex jira on - no", "codex wiki on - no"];

#[tokio::test]
async fn an_agent_that_failed_is_tried_again() {
    let (alone, id) = by_itself().await;
    alone.commit_two("2", &[]);
    alone.fake.fail("codex", "install_copy", "no");
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.left().await, CODEX_LEFT);
    let pending = async |name: &str| field(&alone, name, "agents").await[2]["pending"].clone();
    for name in ["jira", "wiki"] {
        assert_eq!(alone.in_store(name), "2");
        assert_eq!(alone.copy("codex", name), Some((false, true)));
        assert_eq!(alone.copy("agy", name), Some((true, true)));
        assert_eq!(pending(name).await["error"], "no");
    }
    is_tried_in_an_hour(&alone, "install_copy").await;
    for name in ["jira", "wiki"] {
        assert_eq!(alone.copy("codex", name), Some((true, true)));
        assert_eq!(pending(name).await, Value::Null);
    }

    alone.set_auto("wiki", false).await;
    alone.fake.fail("codex", "install_copy", "no");
    for name in ["jira", "wiki"] {
        alone.fake.take("codex", name);
    }
    alone.look_and_rest().await;
    assert_eq!(alone.left().await, CODEX_LEFT);
    assert!(alone.switch("jira", "codex", false).await.is_some());
    let left = ["codex jira off - no", "codex wiki on - no"];
    assert_eq!(alone.left().await, left);
    alone.clock.advance(HOUR - 1);
    let before = alone.count("codex install_copy jira");
    for _ in 0..3 {
        alone.look_and_rest().await;
    }
    assert_eq!(alone.count("codex install_copy jira"), before);
    alone.fake.mend("codex", "install_copy");
    alone.later(1).await;
    assert_eq!(alone.left().await, left[1..]);
    assert_eq!(alone.copy("codex", "jira"), Some((true, false)));
    assert_eq!(alone.copy("codex", "wiki"), None);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_move_waits_for_its_user() {
    let (alone, id) = by_itself().await;
    for name in ["jira", "wiki"] {
        let theirs = own(name, Some("qa"), "0.5.0", true);
        alone.fake.put("codex", theirs);
        alone.leave("codex", name, true, Some("qa")).await;
    }
    alone.commit_two("2", &[("wiki/hooks/hooks.json", "{}")]);
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.in_store("jira"), "2");
    let moves = ["codex jira on qa no", "codex wiki on qa no"];
    assert_eq!(alone.left().await, moves);
    assert_eq!(alone.copy("agy", "jira"), Some((true, true)));
    assert_eq!(alone.copy("codex", "jira"), Some((false, true)));
    alone.commit_two("3", &[]);
    alone.later(HOUR).await;
    assert_eq!(alone.in_store("jira"), "3");
    assert_eq!(alone.left().await, moves);
    let has_own = |name: &str| {
        let plugins = alone.fake.plugins("codex");
        plugins.iter().any(|p| p.name == name && !p.ours)
    };
    assert!(has_own("jira") && has_own("wiki"));

    assert_eq!(alone.settle("jira", "codex").await, None);
    assert_eq!(alone.left().await, moves[1..]);
    assert!(!has_own("jira"));
    assert_eq!(alone.copy("codex", "jira"), Some((true, true)));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_cannot_be_read_is_tried_again() {
    let (alone, id) = by_itself().await;
    alone.fake.fail("claude", "list", "no");
    alone.fake.fail("codex", "list", "no");
    alone.look_and_rest().await;
    let forget = "DELETE FROM plugin_settings WHERE plugin = 'wiki'";
    assert_eq!(alone.db(|c| c.execute(forget, [])).await, 3);
    alone.commit_two("2", &[]);
    alone.refresh_and_rest(&id).await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["2", "2"]);
    assert_eq!(alone.left().await, CODEX_LEFT[..1]);
    assert_eq!(alone.copy("codex", "jira"), Some((false, true)));
    is_tried_in_an_hour(&alone, "list").await;
    assert_eq!(alone.copy("codex", "jira"), Some((true, true)));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn tries_again_with_every_marketplace_off() {
    let (alone, id) = by_itself().await;
    alone.set_marketplace_auto(&id, false).await;
    alone.commit_two("2", &[]);
    alone.fake.fail("codex", "install_copy", "no");
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.left().await, CODEX_LEFT);
    is_tried_in_an_hour(&alone, "install_copy").await;
    assert_eq!(alone.copy("codex", "jira"), Some((true, true)));
    alone.plugins.shutdown().await;
}

/// Only Windows keeps a folder with an open file in it from being moved.
#[cfg(windows)]
#[tokio::test]
async fn one_in_use_is_tried_again() {
    let (alone, id) = by_itself().await;
    let skill = "plugins/jira/skills/a/SKILL.md";
    let open = std::fs::File::open(alone.inner().store().join(skill)).unwrap();
    alone.commit_two("2", &[]);
    let copies = || KINDS.map(|kind| alone.copy(kind, "jira"));
    let before = copies();
    alone.refresh_and_rest(&id).await;
    let error = json!({
        "code": "IN_USE",
        "message": "Some of its files are in use. End the conversations that use it, \
                    then try again.",
    });
    assert_eq!(field(&alone, "jira", "autoError").await, error);
    assert_eq!(field(&alone, "wiki", "autoError").await, Value::Null);
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    assert_eq!(copies(), before);
    assert_eq!(alone.left().await, [""; 0]);

    drop(open);
    alone.later(HOUR).await;
    assert_eq!(alone.in_store("jira"), "2");
    assert_eq!(field(&alone, "jira", "autoError").await, Value::Null);
    alone.plugins.shutdown().await;
}

fn commit_far(alone: &Alone, version: &str) {
    let skill = format!("{SKILL}{version}");
    let files = [("skills/a/SKILL.md", &*skill)];
    alone.git.commit(&url_of("far"), &files);
}

async fn with_far() -> (Alone, String) {
    let configure = |knobs: &mut crate::alone::Knobs| knobs.auto = true;
    let alone = Alone::start_three(&KINDS, configure).await;
    commit_far(&alone, "1");
    let mut offered = offering("more", &["far"]);
    offered["plugins"][0]["source"] = json!({ "source": "url", "url": url_of("far") });
    let id = alone.add("more", &offered, &[]).await;
    assert_eq!(alone.take(&id, "far").await, None);
    (alone, id)
}

async fn fail_to_update(alone: &Alone, id: &str, version: &str) {
    alone.set_auto("far", false).await;
    assert_eq!(field(alone, "far", "autoError").await, Value::Null);
    commit_far(alone, version);
    alone.refresh_and_rest(id).await;
    assert!(!field(alone, "far", "update").await.is_null());
    alone.git.fail(&url_of("far"), "it is gone");
    alone.set_auto("far", true).await;
    alone.quiet().await;
    assert_eq!(field(alone, "far", "autoError").await, it_is_gone());
    alone.git.mend(&url_of("far"));
}

fn it_is_gone() -> Value {
    json!({ "code": "DOWNLOAD_FAILED", "message": "it is gone" })
}

#[tokio::test]
async fn says_why_it_was_not_replaced() {
    let (mut alone, id) = with_far().await;
    fail_to_update(&alone, &id, "2").await;
    alone.restart().await;
    assert_eq!(field(&alone, "far", "autoError").await, it_is_gone());
    assert_eq!(alone.in_store("far"), "1");

    assert_eq!(alone.update("far").await, None);
    assert_eq!(alone.in_store("far"), "2");
    assert_eq!(field(&alone, "far", "autoError").await, Value::Null);

    fail_to_update(&alone, &id, "3").await;
    alone.set_auto("far", false).await;
    assert_eq!(field(&alone, "far", "autoError").await, Value::Null);

    fail_to_update(&alone, &id, "4").await;
    assert_eq!(alone.uninstall("far").await, None);
    assert_eq!(field(&alone, "far", "installed").await, false);
    assert_eq!(field(&alone, "far", "autoError").await, Value::Null);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_is_tried_again_while_the_newer_one_fails() {
    let (alone, id) = with_far().await;
    let settled = || alone.log().matches(" settle done").count();
    let left = ["codex far on - no"];
    alone.fake.fail("codex", "install_copy", "no");
    commit_far(&alone, "2");
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.in_store("far"), "2");
    assert_eq!(alone.left().await, left);

    alone.fake.mend("codex", "install_copy");
    let before = settled();
    commit_far(&alone, "3");
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.in_store("far"), "3");
    assert_eq!(alone.left().await, [""; 0]);
    assert_eq!(alone.copy("codex", "far"), Some((true, true)));
    assert_eq!(settled(), before);

    alone.fake.fail("codex", "install_copy", "no");
    commit_far(&alone, "4");
    alone.refresh_and_rest(&id).await;
    assert_eq!(alone.in_store("far"), "4");
    assert_eq!(alone.left().await, left);
    let theirs = own("far", Some("more"), "0.5.0", true);
    alone.fake.put("claude", theirs);
    alone.leave("claude", "far", true, Some("more")).await;
    alone.set_auto("far", false).await;
    commit_far(&alone, "5");
    alone.refresh_and_rest(&id).await;
    assert!(!field(&alone, "far", "update").await.is_null());
    alone.git.fail(&url_of("far"), "it is gone");
    alone.fake.mend("codex", "install_copy");
    alone.set_auto("far", true).await;
    alone.quiet().await;
    assert_eq!(alone.left().await, ["claude far on more no"]);
    assert_eq!(field(&alone, "far", "autoError").await, it_is_gone());
    assert_eq!(alone.in_store("far"), "4");
    assert_eq!(alone.copy("codex", "far"), Some((true, true)));
    assert_eq!(settled(), before + 1);
    alone.plugins.shutdown().await;
}
