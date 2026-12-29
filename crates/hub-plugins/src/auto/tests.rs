use super::*;
use crate::alone::{Alone, MARKET, update};
use crate::testing::own;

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
    plugins.shutdown().await;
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
    let failed = held.auto.last.as_ref()?.failed.iter();
    Some(failed.map(|not| not.marketplace.clone()).collect())
}

#[tokio::test]
async fn asked_again_while_it_goes_on() {
    let alone = Alone::start(&["codex"]).await;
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
    look(alone.inner(), &mut alone.inner().lock(), Found::default());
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
    look(alone.inner(), &mut alone.inner().lock(), Found::default());
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the end of the look", is_idle).await;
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
