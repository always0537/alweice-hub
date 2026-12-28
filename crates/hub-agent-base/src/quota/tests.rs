//! The quota types' JSON.

use serde_json::{Value, json};

use super::{MAIN_GROUP, Quota, QuotaGroup, QuotaWindow};

#[test]
fn quota_serializes_as_designed() {
    let quota = Quota {
        extra: None,
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows: vec![QuotaWindow {
                id: "5h".to_string(),
                label: "5h".to_string(),
                used_bp: 2010,
                resets_at: Some(1796979600),
            }],
        }],
    };
    let text = serde_json::to_string(&quota).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"groups":[{"id":"main","label":null,"title":null,"windows":[
            {"id":"5h","label":"5h","usedBp":2010,"resetsAt":1796979600}]}]})
    );
    assert_eq!(serde_json::from_str::<Quota>(&text).unwrap(), quota);
}
