use super::*;
use crate::testing::{row, states};

#[tokio::test]
async fn from_a_marketplace_to_the_agents() {
    let mut alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let files = [("jira/skills/a/SKILL.md", SKILL)];
    let id = alone.add("qa", &offering("qa", &["jira"]), &files).await;
    alone.take_events();
    alone.fake.fail_times("codex", "turn_on", "no", 1);
    let failed = alone.ended(alone.plugins.install(id.clone(), "jira".into()));
    let failed = failed.await.unwrap();
    assert_eq!(failed["failures"][0]["agent"], "codex");
    assert_eq!(alone.jobs(), [failed]);
    assert_eq!(alone.take_events().last(), Some(&json!({ "done": true })));
    let turned_on = ["claude", "codex"].map(|kind| format!("{kind} turn_on jira reinstall"));
    assert_eq!(alone.changes(), turned_on);
    assert_eq!(alone.stored(), ["jira"]);
    assert!(alone.work().is_empty());

    alone.put_in_store(&id, "wiki", &[("skills/a/SKILL.md", SKILL)]);
    let listed = alone.list().await;
    assert_eq!(row(&listed, "wiki")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "unknown"]);
    let outside = alone.outside("claude").await;
    assert_eq!(outside, json!({ "error": null, "plugins": [] }));
    alone.settled().await;

    alone.time_passes(KEEP).await;
    assert!(alone.jobs().is_empty());
    alone.clock.advance(60);
    alone.publish("qa", &offering("qa", &[]));
    assert_eq!(alone.refresh(&id).await, None);
    let refreshed = &alone.list().await["marketplaces"][0]["refreshedAt"];
    assert_eq!(*refreshed, "2027-01-15T08:01:00Z");
    assert!(alone.pending().await.is_empty());

    alone.knobs.git = None;
    alone.restart().await;
    assert_eq!(alone.list().await["git"], false);
    alone.plugins.shutdown().await;
}
