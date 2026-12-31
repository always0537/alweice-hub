use serde_json::json;

use crate::alone::Alone;
use crate::testing::failures;

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

#[tokio::test]
async fn the_folders_are_updated_too() {
    let alone = Alone::with_installed(KINDS).await;
    assert_eq!(alone.switch("jira", "c", false).await, None);
    assert_eq!(alone.copy("agy"), None);
    alone.offer_version(2, &[]).await;
    let before = alone.changes().len();
    assert_eq!(alone.update().await, None);
    assert!(alone.has_new_folder());
    assert_eq!(alone.copy("agy"), None);
    let mut changes = alone.changes().split_off(before);
    changes.retain(|call| call.starts_with("agy "));
    assert_eq!(changes, ["agy convert jira"]);

    assert_eq!(alone.switch("jira", "c", true).await, None);
    alone.offer_version(3, &[]).await;
    assert!(alone.has_new_folder());
    assert_eq!(alone.update().await, None);
    assert_eq!(alone.in_store("jira"), "3");
    assert!(alone.has_new_folder());
    assert_eq!(alone.copy("agy"), Some((true, true)));

    alone.offer_version(4, &[]).await;
    alone.fake.fail("agy", "convert", "agy cannot have it");
    let failed = failures(alone.update().await);
    assert_eq!(failed, json!([["c", "agy cannot have it"]]));
    let left = "c jira true - true agy cannot have it";
    assert_eq!(alone.left().await, [left]);
    assert_eq!(alone.copy("codex"), Some((true, true)));
    alone.plugins.shutdown().await;
}
