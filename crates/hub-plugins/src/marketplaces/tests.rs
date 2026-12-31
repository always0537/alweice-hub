use std::time::Duration;

use serde_json::{Value, json};

use super::super::folder::tests::write;
use super::*;
use crate::alone::{Alone, address_of, url_of};
use crate::service::LIMIT;
use crate::testing::{names_in, offering};

#[test]
fn a_swap_that_fails_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let at = |name: &str| tmp.path().join(name);
    let text = |name: &str| fs::read_to_string(at(name).join("x")).ok();
    write(&at("current"), "x", "old");

    let done = swap(&at("new"), &at("current"), &at("old"), || Ok(()));
    assert!(
        done.unwrap_err()
            .starts_with("cannot replace a marketplace: ")
    );
    assert_eq!(text("current").as_deref(), Some("old"));

    write(&at("new"), "x", "new");
    let refused = || Err("no".to_string());
    let done = swap(&at("new"), &at("current"), &at("old"), refused);
    assert_eq!(done, Err("no".to_string()));
    assert_eq!(text("current").as_deref(), Some("old"));

    let done = swap(&at("new"), &at("current"), &at("old"), || Ok(()));
    assert_eq!(done, Ok(()));
    assert_eq!(text("current").as_deref(), Some("new"));
    assert_eq!(text("old").as_deref(), Some("old"));
}

async fn kept(alone: &Alone) -> Vec<Value> {
    let rows = alone.db(|c| rows(c)).await.into_iter();
    let row = |row: Row| {
        json!({ "id": row.id, "name": row.name, "url": row.url, "commit": row.commit,
                "refreshed": row.refreshed_at })
    };
    rows.map(row).collect()
}

fn folders(alone: &Alone) -> Vec<String> {
    names_in(&alone.inner().marketplaces())
}

async fn add_fails(alone: &Alone, url: &str, code: &str, time: Duration) -> Value {
    let before = kept(alone).await;
    let job = alone.begin(alone.plugins.add(address_of(url))).await;
    if !time.is_zero() {
        alone.downloading(url).await;
        alone.time_passes(time).await;
    }
    let failed = alone.end_of(&job).await;
    let failed = failed.unwrap_or_else(|| panic!("{url} was added"));
    assert_eq!(failed["error"]["code"], code, "{failed}");
    assert_eq!(failed["step"], Value::Null);
    assert_ne!(failed["error"]["message"], "");
    assert_eq!(kept(alone).await, before);
    assert!(alone.work().is_empty(), "{code}");
    assert_eq!(folders(alone).len(), before.len(), "{code}");
    failed
}

#[tokio::test]
async fn adds_that_fail() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let fails = |url: String, code: &'static str| {
        let alone = &alone;
        async move { add_fails(alone, &url, code, Duration::ZERO).await }
    };
    let with_user = "https://someone@git.example/none".to_string();
    let failed = fails(with_user, "DOWNLOAD_FAILED").await;
    assert_eq!(failed["url"], url_of("none"));

    alone.git.commit(&url_of("plain"), &[("README.md", "x")]);
    fails(url_of("plain"), "NOT_A_MARKETPLACE").await;
    alone.publish("bad", &json!({ "name": "bad" }));
    let failed = fails(url_of("bad"), "BAD_MARKETPLACE").await;
    assert_eq!(
        failed["error"]["message"],
        "the marketplace has no list of plugins"
    );
    alone.add("one", &offering("qa", &[]), &[]).await;
    alone.publish("two", &offering("qa", &[]));
    let failed = fails(url_of("two"), "ALREADY_ADDED").await;
    assert_eq!(
        failed["error"]["message"],
        "A marketplace called qa is already added."
    );

    alone.git.hold(&url_of("two"));
    add_fails(&alone, &url_of("two"), "TIMED_OUT", LIMIT).await;
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn refreshes_a_marketplace() {
    let mut alone = Alone::start_with(&[], |_| {}).await;
    let url = url_of("qa");
    let id = alone
        .add("qa", &offering("qa", &[]), &[("a.txt", "one")])
        .await;
    alone.put_in_store(&id, "jira", &[("skills/a/SKILL.md", "a")]);
    let folder = alone.inner().marketplaces().join(&id);
    let text = || fs::read_to_string(folder.join("a.txt")).unwrap();
    let installed = alone.inner().store().join("plugins/jira/skills/a/SKILL.md");
    let unknown = alone.plugins.refresh("01NOSUCH".into()).await;
    assert_eq!(unknown, Err(Refused::NotFound));

    alone.publish("qa", &offering("renamed", &[]));
    let commit = alone.git.commit(&url, &[("a.txt", "two")]);
    alone.clock.advance(60);
    assert_eq!(alone.refresh(&id).await, None);
    let now = [json!({
        "id": id, "name": "qa", "url": url, "commit": commit, "refreshed": 1_800_000_060,
    })];
    assert_eq!(kept(&alone).await, now);
    assert_eq!(text(), "two");
    assert!(alone.work().is_empty());
    assert_eq!(fs::read_to_string(&installed).unwrap(), "a");

    alone.clock.advance(60);
    alone.git.fail(&url, "gone");
    let failed = alone.refresh(&id).await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "DOWNLOAD_FAILED", "message": "gone" })
    );
    assert_eq!(failed["kind"], "refresh");
    assert_eq!(failed["marketplace"], id.as_str());
    assert_eq!(failed["url"], Value::Null);
    assert_eq!(kept(&alone).await, now);
    assert_eq!(text(), "two");
    alone.git.mend(&url);
    alone.publish("qa", &json!({ "name": "qa" }));
    let failed = alone.refresh(&id).await.unwrap();
    assert_eq!(failed["error"]["code"], "BAD_MARKETPLACE");
    assert_eq!(kept(&alone).await, now);
    assert_eq!(text(), "two");
    assert_eq!(fs::read_to_string(&installed).unwrap(), "a");

    alone.knobs.git = None;
    alone.restart().await;
    let failed = alone.refresh(&id).await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "DOWNLOAD_FAILED", "message": "git not found" })
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removing_a_marketplace_is_told() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let id = alone.add("qa", &offering("qa", &[]), &[]).await;
    let remove = |id: &str| alone.plugins.remove(id.into());
    alone.take_events();

    assert_eq!(remove("01NOSUCH").await, Err(Refused::NotFound));
    alone.put_in_store(&id, "jira", &[("skills/a/SKILL.md", "a")]);
    let installed = Refused::Installed(vec!["jira".into()]);
    assert_eq!(remove(&id).await, Err(installed));
    assert!(alone.take_events().is_empty());
    fs::remove_dir_all(alone.inner().store()).unwrap();

    let held = alone.git.hold(&url_of("qa"));
    let job = alone.begin(alone.plugins.refresh(id.clone())).await;
    assert_eq!(alone.take_events(), [json!({ "done": false })]);
    assert_eq!(remove(&id).await, Err(Refused::Busy));
    assert!(alone.take_events().is_empty());
    held.add_permits(1);
    assert_eq!(alone.end_of(&job).await, None);
    assert_eq!(alone.take_events(), [json!({ "done": true })]);

    assert_eq!(remove(&id).await, Ok(()));
    assert_eq!(alone.take_events(), [json!({ "done": true })]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removes_a_marketplace() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let id = alone.add("qa", &offering("qa", &[]), &[]).await;
    let other = alone.add("other", &offering("other", &[]), &[]).await;
    let remove = |id: &str| alone.plugins.remove(id.into());
    assert_eq!(remove("01NOSUCH").await, Err(Refused::NotFound));

    for name in ["jira", "jenkins"] {
        alone.put_in_store(&id, name, &[("skills/a/SKILL.md", "a")]);
    }
    let installed = Refused::Installed(vec!["jenkins".into(), "jira".into()]);
    assert_eq!(remove(&id).await, Err(installed));
    fs::remove_dir_all(alone.inner().store()).unwrap();

    let held = alone.git.hold(&url_of("qa"));
    let job = alone.begin(alone.plugins.refresh(id.clone())).await;
    assert_eq!(alone.plugins.refresh(id.clone()).await, Ok(job.clone()));
    assert_eq!(remove(&id).await, Err(Refused::Busy));
    held.add_permits(9);
    assert_eq!(alone.end_of(&job).await, None);

    alone.git.fail(&url_of("qa"), "gone");
    assert!(alone.refresh(&id).await.is_some());
    assert_eq!(folders(&alone).len(), 2);
    assert_eq!(remove(&id).await, Ok(()));
    let left = kept(&alone).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], other.as_str());
    assert_eq!(folders(&alone), [other]);
    assert!(alone.work().is_empty());
    assert!(alone.jobs().is_empty());
    assert_eq!(remove(&id).await, Err(Refused::NotFound));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_marketplace_with_work_stays() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    let id = alone.add_jira("qa").await;
    let other = alone.add_jira("other").await;
    for method in ["turn_on", "turn_off", "remove"] {
        let held = fake.hold("claude", method);
        let begun = match method {
            "turn_on" => plugins.install(id.clone(), "jira".into()).await,
            "turn_off" => {
                let off = plugins.switch("jira".into(), "claude".into(), false);
                off.await
            }
            _ => plugins.uninstall("jira".into()).await,
        };
        assert_eq!(plugins.remove(id.clone()).await, Err(Refused::Busy));
        held.add_permits(9);
        assert_eq!(alone.end_of(&begun.unwrap()).await, None, "{method}");
    }
    let held = fake.hold("claude", "turn_on");
    let job = alone.begin(plugins.install(other, "jira".into())).await;
    assert_eq!(plugins.remove(id).await, Ok(()));
    held.add_permits(9);
    assert_eq!(alone.end_of(&job).await, None);
    alone.plugins.shutdown().await;
}
