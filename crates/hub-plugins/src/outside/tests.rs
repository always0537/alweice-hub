use serde_json::json;

use super::*;
use crate::alone::Alone;
use crate::testing::{SKILL, found, own, states};

#[tokio::test]
async fn installed_outside_the_hub() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let offered =
        ["jira", "jenkins", "slack"].map(|name| json!({ "name": name, "source": "./all" }));
    let offered = json!({ "name": "qa", "plugins": offered });
    let files = [("all/skills/a/SKILL.md", SKILL)];
    let id = alone.add("qa", &offered, &files).await;
    alone.put_in_store(&id, "slack", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("slack", true, true));
    fake.put("claude", found("jira", false, true));
    fake.put("claude", found("jenkins", true, false));
    fake.put("codex", found("jira", false, false));
    fake.put("codex", found("another", false, true));
    let other_hub = Found {
        from_other_hub: true,
        ..own("slack", Some("alweice-hub-zq81"), "1.0.0", true)
    };
    fake.put("codex", other_hub);

    let theirs = |kind: &str, name: &str, marketplace: &str, enabled: bool, blocked: &str| {
        json!({ "name": name, "marketplace": marketplace, "version": "1.0.0", "enabled": enabled,
                "kind": kind, "project": false, "move": null, "blocked": blocked, "extras": [] })
    };
    assert_eq!(
        alone.outside("claude").await,
        json!({ "error": null, "plugins": [
            theirs("leftover", "jenkins", "alweice-hub-test", false, "leftover"),
            theirs("own", "jira", "elsewhere", true, "no_marketplace"),
        ] })
    );
    assert_eq!(
        alone.outside("codex").await,
        json!({ "error": null, "plugins": [
            theirs("own", "another", "elsewhere", true, "no_marketplace"),
            theirs("own", "jira", "elsewhere", false, "no_marketplace"),
            theirs("other_hub", "slack", "alweice-hub-zq81", true, "other_hub"),
        ] })
    );
    let listed = alone.list().await;
    assert_eq!(states(&listed, "jira"), ["unknown", "unknown"]);
    assert_eq!(states(&listed, "jenkins"), ["unknown", "unknown"]);
    assert_eq!(states(&listed, "slack"), ["on", "unknown"]);
    alone.plugins.shutdown().await;
}
