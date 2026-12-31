use std::collections::BTreeSet;
use std::fs;
use std::time::Duration;

use hub_agent_base::Kinds;
use hub_agent_base::plugins::MARKER_FILE;
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;

use super::*;
use crate::alone::{Alone as Hub, url_of};
use crate::service::{KEEP, LIMIT, SETTLE_LIMIT, SYNC, Settings};
use crate::testing::{SKILL, file_url, names_in, offering, row, sh, states, write};
use crate::{Hooks, address, store};

const START: i64 = 1_800_000_000;

#[test]
fn when_it_is_due() {
    let now = 1_800_000_000;
    let hour = 60 * 60;
    for (refreshed, failed, expected) in [
        (now - hour + 1, None, false),
        (now - hour, None, true),
        (now - 5 * hour, Some(now - hour + 1), false),
        (now - 5 * hour, Some(now - hour), true),
        (now + 1, None, true),
        (now - 5 * hour, Some(now + 1), true),
        (now, None, false),
    ] {
        let due = is_due(refreshed, failed, now);
        assert_eq!(due, expected, "{refreshed} {failed:?}");
    }
}

struct Alone {
    dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    plugins: Plugins,
}

impl Alone {
    async fn start(auto: bool) -> Alone {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(START));
        let plugins = Plugins::start(Settings {
            data_dir: dir.path().join("data"),
            agent_env: None,
            kinds: Kinds::new(&[]),
            drivers: None,
            db: {
                fs::create_dir(dir.path().join("data")).unwrap();
                Db::new(store::open(&dir.path().join("data")).unwrap())
            },
            clock: clock.clone(),
            log: Log::new(dir.path()),
            git: Hooks::default().git(),
            limit: LIMIT,
            settle_limit: SETTLE_LIMIT,
            sync: SYNC,
            keep: KEEP,
            auto,
            publish: Arc::new(|_, _| {}),
            notices: tokio::sync::mpsc::unbounded_channel().0,
        });
        Alone {
            plugins: plugins.await.unwrap(),
            dir,
            clock,
        }
    }

    fn inner(&self) -> &Arc<Inner> {
        &self.plugins.0
    }

    fn repo(&self, name: &str) -> PathBuf {
        self.dir.path().join("repos").join(name)
    }

    async fn add(&self, name: &str, far: Option<&str>) -> String {
        let repo = self.repo(name);
        let gone = file_url(&self.repo("gone"));
        let plugin = |far| json!({ "name": far, "source": { "source": "url", "url": gone } });
        let plugins: Vec<Value> = far.into_iter().map(plugin).collect();
        let offered = json!({ "name": name, "plugins": plugins });
        write(
            &repo,
            ".claude-plugin/marketplace.json",
            &offered.to_string(),
        );
        sh(&repo, &["init", "-q", "-b", "main"]);
        sh(&repo, &["add", "--all"]);
        sh(&repo, &["commit", "-q", "--no-verify", "-m", "x"]);
        let Ok(address) = address::parse(&file_url(&repo)) else {
            panic!("not an address")
        };
        self.plugins.add(address).await.unwrap();
        self.settled().await;
        let db = &self.inner().settings.db;
        let row = db.call(|c| marketplaces::rows(c)).await.unwrap().pop();
        let id = row.unwrap().id;
        if let Some(far) = far {
            let folder = self.inner().store().join("plugins").join(far);
            write(&folder, "skills/a/SKILL.md", "x");
            let marker = json!({
                "plugin": far, "marketplace": id, "marketplaceName": name, "commit": "c",
                "packedAt": "2026-12-26T00:00:00Z", "hub": "01H",
            });
            write(&folder, MARKER_FILE, &marker.to_string());
        }
        id
    }

    fn take_away(&self, name: &str) {
        let repo = self.repo(name);
        fs::rename(&repo, repo.with_extension("away")).unwrap();
    }

    async fn settled(&self) {
        let ended = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                {
                    let held = self.inner().lock();
                    let is_running = held.checks.running;
                    assert!(!is_running || held.auto.last.is_none());
                    let is_over = held.auto.is_idle() && held.unfinished_tasks().is_empty();
                    if !is_running && is_over {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        ended.await.expect("it goes on");
    }

    fn told(&self) -> Option<Found> {
        let told = self.inner().lock().auto.last.take();
        told.map(|(found, _)| found)
    }

    async fn refresh(&self, id: &str) {
        self.plugins.refresh(id.to_string()).await.unwrap();
        self.settled().await;
    }
}

fn failures(found: &Found) -> Vec<(&str, Option<&str>, &str)> {
    let failed = found.failed.iter();
    failed
        .map(|not| (&*not.marketplace, not.plugin.as_deref(), not.why.code))
        .collect()
}

fn ids(ids: &[&String]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

const FAILED: &str = "DOWNLOAD_FAILED";

#[tokio::test]
async fn what_a_round_tells() {
    let alone = Alone::start(true).await;
    let good = alone.add("good", None).await;
    let bad = alone.add("bad", None).await;
    let holder = alone.add("holder", Some("far")).await;
    let off_bad = alone.add("off-bad", None).await;
    let off_holder = alone.add("off-holder", Some("other")).await;
    alone.take_away("bad");
    alone.take_away("off-bad");
    for id in [&off_bad, &off_holder] {
        let set = alone.plugins.set_marketplace_auto(id.clone(), false);
        set.await.unwrap();
    }
    assert_eq!(alone.told(), None);

    alone.clock.advance(FRESH + 1);
    alone.plugins.check().await.unwrap();
    alone.settled().await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&good, &holder, &off_holder]));
    let failed = [(&*bad, None, FAILED), (&*holder, Some("far"), FAILED)];
    assert_eq!(failures(&told), failed);
    assert_eq!(alone.told(), None);

    alone.clock.advance(EVERY);
    look_for_due(alone.inner()).await;
    alone.settled().await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&good, &holder]));
    assert_eq!(failures(&told), failed);

    alone.clock.advance(EVERY);
    look_for_due(alone.inner()).await;
    {
        let mut held = alone.inner().lock();
        held.checks.removed(&good);
        for item in &mut held.checks.round {
            item.is_late = item.marketplace == bad;
        }
    }
    alone.settled().await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&holder]));
    assert_eq!(failures(&told), failed[1..]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_a_refresh_tells() {
    let alone = Alone::start(true).await;
    let near = alone.add("near", None).await;
    let holder = alone.add("holder", Some("far")).await;
    alone.told();
    let failed = |marketplace: &str, plugin: Option<&str>| NotChecked {
        marketplace: marketplace.to_string(),
        plugin: plugin.map(str::to_string),
        why: Failure::new(FAILED, "x"),
    };

    alone.refresh(&holder).await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&holder]));
    assert_eq!(failures(&told), [(&*holder, Some("far"), FAILED)]);

    {
        let mut held = alone.inner().lock();
        held.checks.running = true;
        held.checks.found.fail(failed(&near, None));
        held.checks.found.fail(failed(&holder, None));
    }
    alone.plugins.refresh(near.clone()).await.unwrap();
    let is_over = || alone.inner().lock().unfinished_tasks().is_empty();
    while !is_over() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(alone.told(), None);
    alone.inner().lock().checks.running = false;

    alone.refresh(&near).await;
    let told = alone.told().unwrap();
    assert_eq!(told.succeeded, ids(&[&near]));
    assert_eq!(failures(&told), [(&*holder, None, FAILED)]);

    alone.take_away("near");
    alone.refresh(&near).await;
    assert_eq!(alone.told(), None);

    for on in [false, true] {
        let set = alone.plugins.set_plugin_auto("far".to_string(), on);
        set.await.unwrap();
        alone.settled().await;
        assert_eq!(alone.told(), on.then(Found::default));
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_is_told_while_it_is_off() {
    let alone = Alone::start(false).await;
    let near = alone.add("near", None).await;
    let holder = alone.add("holder", Some("far")).await;
    alone.refresh(&near).await;
    alone.refresh(&holder).await;
    for on in [false, true] {
        let set = alone.plugins.set_plugin_auto("far".to_string(), on);
        set.await.unwrap();
    }
    assert_eq!(alone.told(), None);
    assert_eq!(alone.inner().lock().checks.found, Found::default());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn no_round_starts_while_the_core_stops() {
    let alone = Alone::start(true).await;
    alone.add("near", None).await;
    alone.clock.advance(EVERY);
    alone.plugins.shutdown().await;
    look_for_due(alone.inner()).await;
    let held = alone.inner().lock();
    assert!(!held.checks.running);
    assert!(held.checks.round.is_empty());
}

#[test]
fn what_was_found_later_counts() {
    let failed = |marketplace: &str, plugin: Option<&str>, why: &str| NotChecked {
        marketplace: marketplace.to_string(),
        plugin: plugin.map(str::to_string),
        why: Failure::new(FAILED, why),
    };
    let mut found = Found::default();
    found.succeed("a");
    found.fail(failed("a", Some("jira"), "one"));
    found.fail(failed("a", Some("JIRA"), "two"));
    found.fail(failed("a", Some("wiki"), "one"));
    let is_two = |not: &NotChecked| not.why.message == "two";
    assert_eq!(found.failed.iter().filter(|not| is_two(not)).count(), 1);
    assert_eq!(found.failed.len(), 2);
    assert_eq!(found.succeeded, ids(&[&"a".to_string()]));

    found.fail(failed("a", None, "one"));
    assert!(found.succeeded.is_empty());
    assert_eq!(found.failed.len(), 3);
    found.succeed("a");
    assert!(found.failed.is_empty());
}

const MANIFEST: &str = ".claude-plugin/plugin.json";
const VERSION_2: (&str, &str) = (MANIFEST, r#"{"version":"2.0.0"}"#);
const VERSION_3: (&str, &str) = (MANIFEST, r#"{"version":"3.0.0"}"#);

async fn by_hand() -> Hub {
    Hub::start_with(&["claude"], |_| {}).await
}

async fn by_itself() -> Hub {
    Hub::start_with(&["claude"], |knobs| knobs.auto = true).await
}

async fn add_market(hub: &Hub, name: &str, plugins: &[&str]) -> String {
    let files: Vec<String> = plugins
        .iter()
        .map(|plugin| format!("{plugin}/skills/a/SKILL.md"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|path| (&**path, SKILL)).collect();
    hub.add(name, &offering(name, plugins), &files).await
}

fn elsewhere(plugins: &[(&str, Value)]) -> Value {
    let plugin = |(name, more): &(&str, Value)| {
        let mut source = json!({ "source": "url", "url": url_of(name) });
        let fields = source.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        json!({ "name": name, "source": source })
    };
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

async fn with_far(hub: Hub) -> (Hub, String) {
    let far = &[("skills/a/SKILL.md", SKILL)];
    hub.git.commit(&url_of("far"), far);
    let id = hub.add("qa", &elsewhere(&[("far", json!({}))]), &[]).await;
    assert_eq!(hub.take(&id, "far").await, None);
    (hub, id)
}

async fn take_only(hub: &Hub, marketplace: &str, plugin: &str) {
    assert_eq!(hub.take(marketplace, plugin).await, None, "{plugin}");
    hub.set_auto(plugin, false).await;
}

async fn kept(hub: &Hub) -> Vec<(String, i64)> {
    let rows = hub.db(|c| marketplaces::rows(c)).await.into_iter();
    rows.map(|row| (row.commit, row.refreshed_at - START))
        .collect()
}

async fn refreshed(hub: &Hub) -> Vec<i64> {
    let rows = kept(hub).await.into_iter();
    rows.map(|(_, refreshed_at)| refreshed_at).collect()
}

async fn field(hub: &Hub, plugin: &str, key: &str) -> Value {
    row(&hub.list().await, plugin)[key].clone()
}

async fn update(hub: &Hub, plugin: &str) -> Value {
    field(hub, plugin, "update").await
}

async fn page_opened(hub: &Hub) -> Value {
    hub.check_and_rest().await;
    hub.checks()
}

async fn page_opened_later(hub: &Hub, secs: i64) -> Value {
    hub.clock.advance(secs);
    page_opened(hub).await
}

fn downloads(hub: &Hub, name: &str) -> usize {
    hub.git.downloads(&url_of(name))
}

fn asks(hub: &Hub, name: &str) -> usize {
    hub.git.asks(&url_of(name))
}

fn newer(version: Value) -> Value {
    json!({ "version": version, "blocked": null, "extras": [], "addsMcpServers": 0 })
}

fn checking(marketplace: &str) -> Value {
    json!([{ "marketplace": marketplace, "checking": true, "error": null }])
}

#[tokio::test]
async fn does_not_hold_up_the_jobs() {
    let hub = by_hand().await;
    let id = add_market(&hub, "qa", &["jira", "other"]).await;
    let held = hub.git.hold(&url_of("qa"));
    hub.clock.advance(FRESH + 1);
    hub.plugins.check().await.unwrap();
    hub.downloading(&url_of("qa")).await;
    assert_eq!(hub.checks(), checking(&id));
    assert_eq!(hub.list().await["checks"], checking(&id));
    assert!(hub.jobs().is_empty());

    assert_eq!(hub.take(&id, "jira").await, None);
    assert_eq!(hub.switch("jira", "claude", false).await, None);
    assert_eq!(states(&hub.list().await, "jira"), ["off"]);

    hub.plugins.check().await.unwrap();
    assert_eq!(hub.checks(), checking(&id));
    assert_eq!(downloads(&hub, "qa"), 2);
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(downloads(&hub, "qa"), 2);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_check_that_fails() {
    let hub = by_hand().await;
    let id = add_market(&hub, "qa-Zq81", &["jira"]).await;
    let (url, before) = (url_of("qa-Zq81"), kept(&hub).await);
    let downloads = || hub.git.downloads(&url);
    hub.git.fail(&url, &format!("{url} is gone"));

    let error = format!("{url} is gone");
    let expected = json!([{ "marketplace": id, "checking": false, "error": error }]);
    assert_eq!(page_opened_later(&hub, FRESH + 1).await, expected);
    let listed = hub.list().await;
    assert_eq!(listed["checks"], expected);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    assert_eq!(kept(&hub).await, before);
    assert_eq!(downloads(), 2);
    let log = hub.log();
    assert!(log.contains(FAILED) && !log.contains("Zq81"), "{log}");

    assert_eq!(page_opened_later(&hub, AGAIN - 1).await, expected);
    assert_eq!(downloads(), 2);
    assert_eq!(page_opened_later(&hub, 1).await, expected);
    assert_eq!(downloads(), 3);

    hub.git.mend(&url);
    assert_eq!(page_opened_later(&hub, AGAIN).await, json!([]));
    assert_eq!(downloads(), 4);

    hub.git.fail(&url, "gone");
    let failed = page_opened_later(&hub, FRESH + 1).await;
    assert_eq!(failed.as_array().unwrap().len(), 1);
    hub.git.mend(&url);
    let held = hub.git.hold(&url);
    let job = hub.begin(hub.plugins.refresh(id)).await;
    assert_eq!(hub.checks(), json!([]));
    held.add_permits(9);
    assert_eq!(hub.end_of(&job).await, None);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(downloads(), 6);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_check_that_comes_too_late() {
    let hub = by_hand().await;
    let (id, qa) = (add_market(&hub, "qa", &["jira"]).await, url_of("qa"));
    hub.clock.advance(FRESH + 1);
    let held = hub.git.hold(&qa);
    hub.plugins.check().await.unwrap();
    hub.downloading(&qa).await;
    hub.git.hold(&qa).add_permits(9);
    let commit = hub.git.commit(&qa, &[("README.md", "refreshed")]);
    assert_eq!(hub.refresh(&id).await, None);
    let now = [(commit, FRESH + 1)];
    assert_eq!(kept(&hub).await, now);
    hub.git.commit(&qa, &[("README.md", "checked")]);
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(downloads(&hub, "qa"), 3);
    assert_eq!(kept(&hub).await, now);
    let readme = hub.inner().marketplaces().join(&id).join("README.md");
    assert_eq!(fs::read_to_string(readme).unwrap(), "refreshed");

    hub.clock.advance(FRESH + 1);
    let held = hub.git.hold(&qa);
    hub.plugins.check().await.unwrap();
    hub.downloading(&qa).await;
    assert_eq!(hub.plugins.remove(id).await, Ok(()));
    assert_eq!(hub.checks(), json!([]));
    held.add_permits(9);
    hub.quiet().await;
    assert!(hub.work().is_empty());
    assert_eq!(downloads(&hub, "qa"), 4);
    assert_eq!(hub.checks(), json!([]));
    assert!(kept(&hub).await.is_empty());
    assert!(names_in(&hub.inner().marketplaces()).is_empty());
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn tells_when_a_round_starts_and_ends() {
    let mut hub = Hub::start_with(&[], |_| {}).await;
    for name in ["one-Zq81", "two-Zq81"] {
        add_market(&hub, name, &[]).await;
    }
    hub.restart().await;
    hub.quiet().await;
    hub.take_events();
    assert_eq!(page_opened_later(&hub, FRESH + 1).await, json!([]));
    let told = [json!({ "done": false }), json!({ "done": true })];
    assert_eq!(hub.take_events(), told);
    assert_eq!(refreshed(&hub).await, [FRESH + 1; 2]);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn checks_a_plugin_kept_elsewhere() {
    let hub = by_hand().await;
    let (near, away) = (url_of("near"), url_of("away"));
    for url in [&near, &away] {
        hub.git.commit(url, &[("skills/a/SKILL.md", SKILL)]);
    }
    let offered = elsewhere(&[("near", json!({})), ("away", json!({}))]);
    let id = hub.add("qa", &offered, &[]).await;
    assert_eq!(hub.take(&id, "near").await, None);
    assert_eq!(update(&hub, "near").await, Value::Null);

    assert_eq!(page_opened_later(&hub, FRESH + 1).await, json!([]));
    assert_eq!(downloads(&hub, "near"), 2);
    assert_eq!(update(&hub, "near").await, Value::Null);

    let mcp = (".mcp.json", r#"{"mcpServers":{"one":{"command":"x"}}}"#);
    for url in [&near, &away] {
        hub.git.commit(url, &[VERSION_2, mcp]);
    }
    assert_eq!(page_opened_later(&hub, FRESH + 1).await, json!([]));
    let listed = hub.list().await;
    let expected =
        json!({ "version": "2.0.0", "blocked": null, "extras": [], "addsMcpServers": 1 });
    assert_eq!(row(&listed, "near")["update"], expected);
    assert_eq!(row(&listed, "near")["updateError"], Value::Null);
    assert_eq!(row(&listed, "away")["install"], "unchecked");
    assert_eq!((downloads(&hub, "near"), downloads(&hub, "away")), (3, 0));
    assert!(hub.work().is_empty());

    hub.git.commit(&near, &[("hooks/hooks.json", "{}")]);
    assert_eq!(page_opened_later(&hub, FRESH + 1).await, json!([]));
    let blocked = update(&hub, "near").await;
    assert_eq!(blocked["blocked"], "extras");
    assert_eq!(blocked["extras"], json!(["hooks"]));

    let files = [
        (MANIFEST, r#"{"skills":"./more"}"#),
        ("more/a/SKILL.md", SKILL),
    ];
    hub.git.commit_without(&near, "hooks", &files);
    assert_eq!(page_opened_later(&hub, FRESH + 1).await, json!([]));
    assert_eq!(update(&hub, "near").await["blocked"], "unreadable");
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_refresh_during_a_check_goes_on_from_there() {
    let (hub, id) = with_far(by_hand().await).await;
    let qa = url_of("qa");
    hub.git.commit(&url_of("far"), &[VERSION_2]);
    hub.clock.advance(FRESH + 1);
    let held = hub.git.hold(&qa);
    hub.plugins.check().await.unwrap();
    hub.downloading(&qa).await;
    assert_eq!(downloads(&hub, "qa"), 2);
    hub.git.hold(&qa).add_permits(9);
    assert_eq!(hub.refresh(&id).await, None);
    let now = kept(&hub).await;
    assert_eq!(hub.checks(), checking(&id));
    assert_eq!(downloads(&hub, "far"), 1);
    hub.git.fail(&qa, "gone");
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(kept(&hub).await, now);
    assert_eq!(downloads(&hub, "far"), 2);
    assert_eq!(update(&hub, "far").await, newer(json!("2.0.0")));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_pinned_plugin() {
    let hub = by_hand().await;
    let files = [("skills/a/SKILL.md", SKILL)];
    let first = hub.git.commit(&url_of("far"), &files);
    let second = hub.git.commit(&url_of("far"), &[("x.md", "x")]);
    let offer = |sha: &str, description: &str| {
        let mut offered = elsewhere(&[("far", json!({ "sha": sha }))]);
        offered["plugins"][0]["description"] = json!(description);
        offered
    };
    let id = hub.add("qa", &offer(&first, "One"), &[]).await;
    assert_eq!(hub.take(&id, "far").await, None);
    assert_eq!(downloads(&hub, "far"), 1);

    for by_hand in [false, false, true] {
        hub.clock.advance(FRESH + 1);
        match by_hand {
            true => hub.refresh_and_rest(&id).await,
            false => assert_eq!(page_opened(&hub).await, json!([])),
        }
        let now = row(&hub.list().await, "far");
        assert_eq!(now["install"], "yes");
        assert_eq!(now["update"], Value::Null);
        assert_eq!(downloads(&hub, "far"), 1);
        hub.git.commit(&url_of("qa"), &[("README.md", "x")]);
    }

    for (sha, times) in [(&first, 2), (&second, 3)] {
        hub.publish("qa", &offer(sha, "Two"));
        assert_eq!(page_opened_later(&hub, FRESH + 1).await, json!([]));
        assert_eq!(downloads(&hub, "far"), times);
        assert_eq!(update(&hub, "far").await, newer(Value::Null));
    }
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn checks_what_was_never_checked() {
    let (hub, id) = with_far(by_hand().await).await;
    let far = url_of("far");
    hub.git.commit(&far, &[("x.md", "x")]);
    assert_eq!(page_opened(&hub).await, json!([]));
    assert_eq!((downloads(&hub, "qa"), downloads(&hub, "far")), (1, 1));

    let old = json!({ "extras": [], "version": null, "skills": 1, "mcp": {},
                      "claudeOnlyText": false });
    let changes = [
        "DELETE FROM plugin_checks WHERE ?1 <> ''",
        "UPDATE plugin_checks SET result = ?1",
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let old = old.to_string();
        hub.db(move |c| c.execute(change, [&old])).await;
        assert_eq!(update(&hub, "far").await, Value::Null);
        let held = hub.git.hold(&far);
        hub.plugins.check().await.unwrap();
        assert_eq!(hub.checks(), checking(&id));
        held.add_permits(9);
        hub.quiet().await;
        assert_eq!(hub.checks(), json!([]));
        let times = (downloads(&hub, "qa"), downloads(&hub, "far"));
        assert_eq!(times, (1, 2 + at));
        assert_eq!(update(&hub, "far").await, newer(Value::Null));
    }
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_plugin_elsewhere_that_cannot_be_checked() {
    let (hub, _) = with_far(by_hand().await).await;
    let far = url_of("far");
    let before = row(&hub.list().await, "far");
    let error_later = async |secs: i64| {
        assert_eq!(page_opened_later(&hub, secs).await, json!([]));
        let now = row(&hub.list().await, "far");
        for field in ["installed", "version", "skills", "mcpServers", "agents"] {
            assert_eq!(now[field], before[field], "{field}");
        }
        now["updateError"].clone()
    };

    hub.git.fail(&far, "it is gone");
    assert_eq!(error_later(FRESH + 1).await, "it is gone");
    assert_eq!(downloads(&hub, "far"), 2);
    assert_eq!(update(&hub, "far").await, Value::Null);
    assert_eq!(error_later(AGAIN - 1).await, "it is gone");
    assert_eq!(downloads(&hub, "far"), 2);

    hub.git.mend(&far);
    hub.git.commit(&far, &[(MANIFEST, "{")]);
    let broken = error_later(1).await;
    let broken = broken.as_str().unwrap();
    assert!(broken.contains("plugin.json is not valid JSON"), "{broken}");
    assert_eq!(downloads(&hub, "far"), 3);

    hub.git.commit(&far, &[VERSION_2]);
    assert_eq!(error_later(AGAIN).await, Value::Null);
    assert_eq!(update(&hub, "far").await, newer(json!("2.0.0")));
    assert_eq!((downloads(&hub, "qa"), downloads(&hub, "far")), (2, 4));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_refresh_checks_the_rest() {
    let (hub, id) = with_far(by_hand().await).await;
    let (qa, far) = (url_of("qa"), url_of("far"));
    hub.git.fail(&far, "gone");
    page_opened_later(&hub, FRESH + 1).await;
    assert_eq!(field(&hub, "far", "updateError").await, "gone");
    hub.git.mend(&far);
    hub.git.commit(&far, &[VERSION_2]);

    let held = hub.git.hold(&qa);
    let job = hub.begin(hub.plugins.refresh(id.clone())).await;
    assert_eq!(field(&hub, "far", "updateError").await, Value::Null);
    held.add_permits(9);
    assert_eq!(hub.end_of(&job).await, None);
    hub.quiet().await;
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(update(&hub, "far").await, newer(json!("2.0.0")));

    hub.git.commit(&far, &[VERSION_3]);
    let held = hub.git.hold(&far);
    assert_eq!(hub.refresh(&id).await, None);
    assert_eq!(hub.checks(), checking(&id));
    assert!(hub.jobs().is_empty());
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(update(&hub, "far").await, newer(json!("3.0.0")));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_is_downloaded_when_nothing_changed() {
    let (hub, id) = with_far(by_itself().await).await;
    hub.set_auto("far", false).await;
    hub.git.commit(&url_of("far"), &[VERSION_2]);
    hub.refresh_and_rest(&id).await;
    assert_eq!(update(&hub, "far").await["version"], "2.0.0");
    let found = async || {
        let sql = "SELECT group_concat(marketplace_id || plugin || commit_id || result)
                   FROM plugin_checks";
        hub.db(|c| c.query_row(sql, [], |r| r.get::<_, String>(0)))
            .await
    };
    let before = found().await;
    let mark = hub.inner().marketplaces().join(&id).join("mark");
    fs::write(&mark, "").unwrap();
    let times = || (downloads(&hub, "qa"), downloads(&hub, "far"));
    assert_eq!(times(), (2, 2));

    let held = hub.git.hold(&url_of("far"));
    hub.clock.advance(EVERY);
    hub.look_around().await;
    hub.downloading(&url_of("far")).await;
    assert_eq!(update(&hub, "far").await["version"], "2.0.0");
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(refreshed(&hub).await, [EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(update(&hub, "far").await["version"], "2.0.0");
    assert_eq!(times(), (2, 2));
    assert_eq!(found().await, before);
    assert!(mark.exists());
    for _ in 0..3 {
        hub.look_and_rest().await;
    }
    assert_eq!(asks(&hub, "qa"), 1);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn an_hour_later_the_newer_one_is_there() {
    let hub = by_itself().await;
    let id = add_market(&hub, "qa", &["jira"]).await;
    take_only(&hub, &id, "jira").await;
    let manifest = format!("jira/{MANIFEST}");
    let commit = hub.git.commit(&url_of("qa"), &[(&manifest, VERSION_2.1)]);
    hub.later(EVERY).await;
    assert_eq!(kept(&hub).await, [(commit, EVERY)]);
    assert_eq!(update(&hub, "jira").await["version"], "2.0.0");
    assert_eq!((asks(&hub, "qa"), downloads(&hub, "qa")), (1, 2));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_is_off_is_left_alone() {
    let hub = by_itself().await;
    add_market(&hub, "one", &[]).await;
    let off = add_market(&hub, "two", &[]).await;
    hub.set_marketplace_auto(&off, false).await;
    hub.later(EVERY).await;
    assert_eq!(refreshed(&hub).await, [EVERY, 0]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(asks(&hub, "one"), 1);
    let of_two = || (asks(&hub, "two"), downloads(&hub, "two"));
    assert_eq!(of_two(), (0, 1));

    let day = FRESH + 1;
    hub.later(day - EVERY).await;
    assert_eq!(refreshed(&hub).await, [day, 0]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(of_two(), (0, 1));
    assert_eq!(page_opened(&hub).await, json!([]));
    assert_eq!(refreshed(&hub).await, [day, day]);
    assert_eq!(of_two(), (0, 2));
    assert_eq!(downloads(&hub, "one"), 1);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn they_are_checked_together() {
    let hub = by_itself().await;
    add_market(&hub, "one", &[]).await;
    hub.later(EVERY / 2).await;
    add_market(&hub, "two", &[]).await;
    assert_eq!(refreshed(&hub).await, [0, EVERY / 2]);
    hub.later(EVERY / 2).await;
    assert_eq!(refreshed(&hub).await, [EVERY, EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!((asks(&hub, "one"), asks(&hub, "two")), (1, 1));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn what_was_missed_is_made_up_once() {
    let mut hub = by_itself().await;
    add_market(&hub, "one", &[]).await;
    let id = add_market(&hub, "two", &["jira"]).await;
    assert_eq!(hub.take(&id, "jira").await, None);
    hub.plugins.shutdown().await;
    hub.clock.advance(5 * EVERY);
    hub.restart().await;
    for _ in 0..4 {
        hub.look_and_rest().await;
        assert_eq!(refreshed(&hub).await, [5 * EVERY, 5 * EVERY]);
        assert_eq!(hub.checks(), json!([]));
        assert_eq!((asks(&hub, "one"), asks(&hub, "two")), (1, 1));
    }
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn plugins_kept_elsewhere_are_looked_at_every_time() {
    let hub = by_itself().await;
    let commit = |name: &str, file| hub.git.commit(&url_of(name), &[file]);
    for name in ["near", "away", "fixed"] {
        commit(name, ("skills/a/SKILL.md", SKILL));
    }
    let sha = commit("fixed", ("x.md", "x"));
    commit("fixed", ("x.md", "newer"));
    let offered = elsewhere(&[
        ("near", json!({})),
        ("away", json!({})),
        ("fixed", json!({ "sha": sha })),
    ]);
    let id = hub.add("qa", &offered, &[]).await;
    take_only(&hub, &id, "near").await;
    take_only(&hub, &id, "fixed").await;
    let of = |name: &str| (asks(&hub, name), downloads(&hub, name));

    hub.later(EVERY).await;
    assert_eq!(refreshed(&hub).await, [EVERY]);
    assert_eq!(of("near"), (1, 1));
    assert_eq!(update(&hub, "near").await, Value::Null);

    commit("near", VERSION_2);
    for hour in [2, 3] {
        hub.later(EVERY).await;
        assert_eq!(refreshed(&hub).await, [hour * EVERY]);
        assert_eq!(of("qa"), (hour as usize, 1));
        assert_eq!(of("near"), (hour as usize, 2));
        assert_eq!(update(&hub, "near").await["version"], "2.0.0");
    }

    commit("qa", ("README.md", "x"));
    hub.later(EVERY).await;
    assert_eq!(refreshed(&hub).await, [4 * EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(of("qa"), (4, 2));
    assert_eq!(of("near"), (4, 2));
    assert_eq!(update(&hub, "near").await["version"], "2.0.0");

    assert_eq!(of("away"), (0, 0));
    assert_eq!(of("fixed"), (0, 1));
    assert_eq!(update(&hub, "fixed").await, Value::Null);
    assert_eq!(field(&hub, "fixed", "install").await, "yes");
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_plugin_elsewhere_that_failed_is_tried_every_time() {
    let (hub, _) = with_far(by_itself().await).await;
    hub.git.fail(&url_of("far"), "gone");
    hub.later(EVERY).await;
    assert_eq!(refreshed(&hub).await, [EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(field(&hub, "far", "updateError").await, "gone");

    hub.git.mend(&url_of("far"));
    hub.later(EVERY).await;
    assert_eq!(refreshed(&hub).await, [2 * EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(field(&hub, "far", "updateError").await, Value::Null);
    assert_eq!((asks(&hub, "far"), downloads(&hub, "far")), (2, 1));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_folder_that_is_gone_is_downloaded_again() {
    let hub = by_itself().await;
    let id = add_market(&hub, "qa", &["jira"]).await;
    let folder = hub.inner().marketplaces().join(&id);
    fs::remove_dir_all(&folder).unwrap();
    hub.later(EVERY).await;
    assert_eq!(refreshed(&hub).await, [EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert!(folder.join(".claude-plugin/marketplace.json").exists());
    assert_eq!((asks(&hub, "qa"), downloads(&hub, "qa")), (1, 2));
    assert_eq!(field(&hub, "jira", "install").await, "yes");
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_refresh_while_it_is_asked_counts() {
    let hub = by_itself().await;
    let (id, qa) = (add_market(&hub, "qa", &[]).await, url_of("qa"));
    let held = hub.git.hold(&qa);
    hub.clock.advance(EVERY);
    hub.look_around().await;
    hub.downloading(&qa).await;
    assert_eq!((asks(&hub, "qa"), downloads(&hub, "qa")), (1, 1));
    hub.git.hold(&qa).add_permits(9);
    let commit = hub.git.commit(&qa, &[("README.md", "refreshed")]);
    assert_eq!(hub.refresh(&id).await, None);
    hub.git.commit(&qa, &[("README.md", "newer")]);
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(kept(&hub).await, [(commit, EVERY)]);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn turning_one_on_checks_what_is_due() {
    let hub = by_itself().await;
    let id = add_market(&hub, "qa", &[]).await;
    hub.set_marketplace_auto(&id, false).await;
    hub.clock.advance(EVERY - 1);
    hub.set_marketplace_auto(&id, true).await;
    assert_eq!(hub.checks(), json!([]));
    hub.set_marketplace_auto(&id, false).await;
    hub.clock.advance(1);
    let held = hub.git.hold(&url_of("qa"));
    hub.set_marketplace_auto(&id, true).await;
    assert_eq!(hub.checks(), checking(&id));
    held.add_permits(9);
    hub.quiet().await;
    assert_eq!(refreshed(&hub).await, [EVERY]);
    assert_eq!(hub.checks(), json!([]));
    assert_eq!((asks(&hub, "qa"), downloads(&hub, "qa")), (1, 1));
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_goes_on_by_itself_when_off() {
    let hub = by_hand().await;
    let id = add_market(&hub, "qa", &["jira"]).await;
    assert_eq!(hub.take(&id, "jira").await, None);
    hub.clock.advance(EVERY);
    for on in [false, true, false] {
        hub.set_marketplace_auto(&id, on).await;
        assert_eq!(hub.checks(), json!([]));
        hub.set_auto("jira", on).await;
        assert_eq!(hub.checks(), json!([]));
    }
    let listed = hub.list().await;
    assert_eq!(listed["marketplaces"][0]["autoUpdate"], false);
    assert_eq!(row(&listed, "jira")["autoUpdate"], false);
    hub.set_marketplace_auto(&id, true).await;
    for _ in 0..3 {
        hub.look_and_rest().await;
    }
    assert_eq!(hub.checks(), json!([]));
    assert_eq!((asks(&hub, "qa"), downloads(&hub, "qa")), (0, 1));
    assert_eq!(refreshed(&hub).await, [0]);
    hub.plugins.shutdown().await;
}
