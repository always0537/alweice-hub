use super::*;
use crate::alone::{Alone, MARKET, update};
use crate::testing::{SKILL, own, sh, write};

/// Whether the unfinished update of the plugin is the Hub's own.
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
    // As when it was put in line between the two looks of a request.
    assert_eq!(plugins.enqueue(update("wiki", false)).unwrap(), wiki);
    assert!(!is_the_hubs(&alone, "wiki"));
    // One of the user's that waits is as good.
    assert_eq!(plugins.enqueue(update("jira", true)).unwrap(), jira);
    assert!(!is_the_hubs(&alone, "jira"));
    busy.add_permits(1);
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["2", "2"]);

    // One that runs stays whose it is.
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

    // What is told of `jira`, when the user asks for it at each of these moments. `wiki` is always
    // the Hub's.
    let names = |looked: Vec<Looked>| -> Vec<String> {
        looked.into_iter().map(|looked| looked.plugin).collect()
    };
    let job_of = |name: &str| {
        let of_it = |job: &Value| job["plugin"] == name && job["kind"] == "update";
        let jobs = json!(plugins.progress());
        let jobs = jobs["jobs"].as_array().unwrap().iter();
        jobs.filter(|job| of_it(job)).count() == 1
    };
    // Before the look.
    alone.offer("5", &both("5")).await;
    let busy = alone.busy("jira").await;
    plugins.update("jira".into()).await.unwrap();
    ask(&alone);
    alone.until("the jobs", || job_of("wiki")).await;
    busy.add_permits(9);
    alone.fake.hold("codex", "install_copy").add_permits(99);
    assert_eq!(names(looked(&alone).await), ["wiki"]);
    // While the Hub's waits.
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
    // While the Hub's runs, and while the user's does, before the store has the new one.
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

/// Has the plugins looked at.
fn ask(alone: &Alone) {
    look(alone.inner(), &mut alone.inner().lock(), Found::default());
}

/// What is handed over once everything that was asked for is done.
async fn looked(alone: &Alone) -> Vec<Looked> {
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the end of the look", is_idle).await;
    let last = alone.inner().lock().auto.last.take();
    last.expect("nothing was handed over").1
}

/// What a round of checks found that failed in the marketplace `id`.
fn found(id: &str) -> Found {
    let mut found = Found::default();
    found.fail(NotChecked {
        marketplace: id.to_string(),
        plugin: None,
        why: Failure::new("DOWNLOAD_FAILED", "x"),
    });
    found
}

/// The marketplaces that failed before the last batch that is over.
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

/// A move can take the place of what failed after the look, and before the job.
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

    // Unless its user asks for it before the job's turn comes.
    let busy = alone.busy("jira").await;
    let id = alone.plugins.enqueue(settle(true)).unwrap();
    assert_eq!(alone.plugins.enqueue(settle(false)).unwrap(), id);
    busy.add_permits(9);
    alone.settled().await;
    assert!(!has_own());
    assert!(db.call(|c| pending::all(c)).await.unwrap().is_empty());
    alone.plugins.shutdown().await;
}

/// What was found in a plugin kept elsewhere, whose content has the id `content`.
fn checked(content: &str) -> Value {
    json!({
        "extras": [], "version": null, "skills": 1, "mcp": {}, "claudeOnlyText": false,
        "content": content, "commit": "f", "entry": "x",
    })
}

/// Looks, and waits until everything that comes of it is over; how many events said that something
/// is done.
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
    // The job, and what was written after it.
    assert_eq!(look_and_wait(&alone).await, 2);
    assert_eq!(why_not(&alone).await, Some(json!("DOWNLOAD_FAILED")));
    // The same again.
    assert_eq!(look_and_wait(&alone).await, 1);
    // Nobody knows more of it.
    alone.offer_far("c3", "jira", None).await;
    assert_eq!(look_and_wait(&alone).await, 0);
    assert_eq!(why_not(&alone).await, Some(json!("DOWNLOAD_FAILED")));
    // There is no newer one any more.
    alone.offer("c4", &[("jira", "1")]).await;
    assert_eq!(look_and_wait(&alone).await, 1);
    assert_eq!(why_not(&alone).await, None);

    // Turned off while its update goes on: nothing is kept.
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

/// Looks; what is handed over of the only plugin.
async fn look_at_one(alone: &Alone) -> Looked {
    ask(alone);
    let mut all = looked(alone).await;
    assert_eq!(all.len(), 1);
    all.remove(0)
}

/// The far plugin is a repository now, with an extra that has this text.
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

    // It is replaced, though not in every agent. A move and what was not tried yet do not count.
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

    // Nobody has looked into it, and what failed in the agent works again.
    alone.offer_far("c3", "jira", None).await;
    alone.fake.mend("codex", "install_copy");
    assert_eq!(look_at_one(&alone).await, looked_at(Store::Unknown, vec![]));

    // It cannot be downloaded.
    alone.offer_far("c4", "jira", Some(checked("other"))).await;
    let Store::NotReplaced { why, content } = look_at_one(&alone).await.store else {
        panic!("another one");
    };
    assert_eq!(why.code, "DOWNLOAD_FAILED");
    assert_eq!(content.as_deref(), Some("other"));

    // Only the download shows that it cannot be installed.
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
    // The next look knows it, and asks for no job.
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
    // The first two have a newer one.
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
    /// Its id, and its extras.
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
    // Something else in the marketplace has changed.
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

    // Kept elsewhere: what was found when it was downloaded.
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

    // As an older Hub wrote it.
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
    // What is told of `jira`, whose newer one cannot be downloaded.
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
    // Why the update failed is there too.
    let jobs = json!(plugins.progress());
    let kinds = jobs["jobs"].as_array().unwrap().iter();
    let kinds: Vec<&Value> = kinds.map(|job| &job["kind"]).collect();
    assert_eq!(kinds, ["update", "settle"]);

    // The user asks for the same while it waits: how the update ended is told all the same, once the
    // agent was tried.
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
