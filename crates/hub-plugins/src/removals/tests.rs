use std::fs;

use hub_agent::adapters;
use serde_json::json;

use crate::alone::Alone;
use crate::service::Refused;
use crate::testing::{SKILL, found, row};

const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];

#[tokio::test]
async fn removes_that_are_refused() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.add_jira("qa").await;
    alone.fake.put("claude", found("jira", false, true));
    for name in ["jira", "none", "../store"] {
        let refused = alone.plugins.uninstall(name.into()).await;
        assert_eq!(refused, Err(Refused::NotFound), "{name}");
    }
    assert!(alone.jobs().is_empty());
    assert!(alone.changes().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_remove_can_be_tried_again() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    fake.fail("claude", "remove", "claude said no");
    let failed = alone.uninstall("jira").await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change CLAUDE" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": "claude", "message": "claude said no" }])
    );
    assert_eq!(row(&alone.list().await, "jira")["installed"], true);
    assert_eq!(fake.ours("claude", "jira"), Some(true));
    assert_eq!(fake.ours("codex", "jira"), None);

    fake.mend("claude", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    assert!(alone.jobs().is_empty());
    assert!(alone.stored().is_empty());
    assert!(fake.plugins("claude").is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removes_only_what_the_hub_installed() {
    let alone = Alone::start_with(&["agy", "claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    let away = alone.home().join(".claude-away");
    alone.add_agent_at("d", "claude", Some(&away)).await;
    fake.put("claude", found("jira", false, true));
    fake.put("claude", found("jira", true, true));
    fake.put("codex", found("jira", false, true));
    fs::remove_dir_all(alone.bin()).unwrap();
    fake.fail("agy", "list", "agy is not there");

    let failed = alone.uninstall("jira").await.unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED");
    assert_eq!(
        failed["failures"],
        json!([{ "agent": "agy", "message": "agy is not there" }])
    );
    assert_eq!(alone.changes(), ["claude remove jira"]);
    assert_eq!(row(&alone.list().await, "jira")["installed"], true);

    fake.mend("agy", "list");
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.changes(), ["claude remove jira"]);
    assert!(alone.stored().is_empty());
    for kind in ["claude", "codex"] {
        assert_eq!(fake.plugins(kind), [found("jira", false, true)]);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_kind_this_version_does_not_have_stops_a_remove() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    alone.add_agent_at("e", "newer", None).await;
    let failed = alone.uninstall("jira").await.unwrap();
    assert_eq!(failed["failures"][0]["agent"], "e");
    assert_ne!(failed["failures"][0]["message"], "");
    assert_eq!(alone.stored(), ["jira"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_waited_for_a_remove() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let plugins = &alone.plugins;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    let held = alone.fake.hold("claude", "remove");
    let first = alone.begin(plugins.uninstall("jira".into())).await;
    for on in [false, true] {
        let refused = plugins.switch("jira".into(), "claude".into(), on).await;
        assert_eq!(refused, Err(Refused::Removing));
    }
    assert_eq!(plugins.uninstall("jira".into()).await.as_ref(), Ok(&first));
    assert_eq!(alone.jobs()[0]["id"], first.as_str());
    held.add_permits(9);
    assert_eq!(alone.end_of(&first).await, None);
    assert_eq!(
        alone.changes(),
        ["claude turn_on jira reinstall", "claude remove jira"]
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_whose_default_folder_is_gone_does_not_stop_a_remove() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    alone.fake.put("codex", found("jira", true, true));
    alone.fake.fail("claude", "list", "claude not found");
    fs::remove_dir_all(alone.bin()).unwrap();
    assert!(alone.uninstall("jira").await.is_some());
    let folder = adapters::find("claude").unwrap().default_dir(&alone.home());
    fs::remove_dir(folder).unwrap();
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.changes(), ["codex remove jira"]);
    assert!(alone.stored().is_empty());
    alone.plugins.shutdown().await;
}
