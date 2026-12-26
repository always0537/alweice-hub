use std::collections::HashMap;
use std::time::Duration;

use hub_agent::quota::{MAIN_GROUP, Quota, QuotaGroup, QuotaWindow};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{IDLE_EVERY, merge_query, merge_turn};
use crate::server::TestHooks;

fn window(id: &str, used_bp: u64) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at: Some(1_796_979_600),
    }
}

fn group(id: &str, windows: Vec<QuotaWindow>) -> QuotaGroup {
    QuotaGroup {
        id: id.to_string(),
        label: (id != MAIN_GROUP).then(|| format!("{id} label")),
        title: (id != MAIN_GROUP).then(|| format!("{id} title")),
        windows,
    }
}

fn quota(groups: Vec<QuotaGroup>) -> Quota {
    Quota {
        groups,
        extra: None,
    }
}

/// The ids and shares of each group: `[["main", "5h=1500", …], …]`.
fn shape(quota: &Quota) -> Value {
    quota
        .groups
        .iter()
        .map(|g| {
            let mut row = vec![json!(g.id)];
            row.extend(
                g.windows
                    .iter()
                    .map(|w| json!(format!("{}={}", w.id, w.used_bp))),
            );
            Value::Array(row)
        })
        .collect()
}

#[test]
fn turn_windows_merge() {
    // No quota yet: the main group alone.
    let merged = merge_turn(None, &[window("5h", 1500)], None);
    assert_eq!(
        serde_json::to_value(&merged).unwrap(),
        json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
            {"id": "5h", "label": "5h", "usedBp": 1500, "resetsAt": 1_796_979_600}
        ]}]})
    );

    // Only 5h is replaced, in place; the others stay.
    let current = quota(vec![group(
        MAIN_GROUP,
        vec![
            window("5h", 1500),
            window("7d", 8600),
            window("model:Fable", 300),
        ],
    )]);
    let merged = merge_turn(Some(current), &[window("5h", 2400)], None);
    assert_eq!(
        shape(&merged),
        json!([["main", "5h=2400", "7d=8600", "model:Fable=300"]])
    );

    // Only 7d.
    let current = quota(vec![group(
        MAIN_GROUP,
        vec![window("5h", 1500), window("7d", 8600)],
    )]);
    let merged = merge_turn(Some(current), &[window("7d", 9000)], None);
    assert_eq!(shape(&merged), json!([["main", "5h=1500", "7d=9000"]]));

    // A window the group lacks goes at its end.
    let current = quota(vec![group(MAIN_GROUP, vec![window("7d", 8600)])]);
    let merged = merge_turn(Some(current), &[window("5h", 100)], None);
    assert_eq!(shape(&merged), json!([["main", "7d=8600", "5h=100"]]));

    // No main group: one goes first.
    let current = quota(vec![group("x", vec![window("5h", 10)])]);
    let merged = merge_turn(Some(current), &[window("7d", 8600)], None);
    assert_eq!(shape(&merged), json!([["main", "7d=8600"], ["x", "5h=10"]]));
    assert_eq!(merged.groups[0].label, None);
    assert_eq!(merged.groups[1].label.as_deref(), Some("x label"));
}

#[test]
fn query_result_keeps_newer_turn_windows() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let after = t0 + Duration::from_secs(1);
    let before = t0 - Duration::from_secs(1);
    let result = || {
        quota(vec![group(
            MAIN_GROUP,
            vec![
                window("5h", 1000),
                window("7d", 2000),
                window("model:Fable", 0),
            ],
        )])
    };
    let current = quota(vec![group(
        MAIN_GROUP,
        vec![
            window("5h", 4200),
            window("7d", 1900),
            window("model:Fable", 50),
        ],
    )]);
    let at = |when: Instant| HashMap::from([((MAIN_GROUP.to_string(), "5h".to_string()), when)]);

    // 5h updated by a turn after the read started: kept.
    let merged = merge_query(Some(&current), result(), t0, &at(after));
    assert_eq!(
        shape(&merged),
        json!([["main", "5h=4200", "7d=2000", "model:Fable=0"]])
    );

    // Updated before the read started: the result's.
    let merged = merge_query(Some(&current), result(), t0, &at(before));
    assert_eq!(
        shape(&merged),
        json!([["main", "5h=1000", "7d=2000", "model:Fable=0"]])
    );

    // At the very time the read started: not newer.
    let merged = merge_query(Some(&current), result(), t0, &at(t0));
    assert_eq!(shape(&merged)[0][1], "5h=1000");

    // No quota yet: the result.
    let merged = merge_query(None, result(), t0, &at(after));
    assert_eq!(merged, result());

    // The result has no main group: one with only 5h goes first.
    let other = quota(vec![group("x", vec![window("7d", 1)])]);
    let merged = merge_query(Some(&current), other, t0, &at(after));
    assert_eq!(shape(&merged), json!([["main", "5h=4200"], ["x", "7d=1"]]));
    assert_eq!(merged.groups[0].label, None);
    assert_eq!(merged.groups[0].title, None);

    // The result's main group lacks 5h: it goes at the end of the group.
    let partial = quota(vec![group(MAIN_GROUP, vec![window("7d", 2000)])]);
    let merged = merge_query(Some(&current), partial, t0, &at(after));
    assert_eq!(shape(&merged), json!([["main", "7d=2000", "5h=4200"]]));

    // A window a turn updated that `current` no longer has is not invented.
    let current = quota(vec![group(MAIN_GROUP, vec![window("7d", 1900)])]);
    let merged = merge_query(Some(&current), result(), t0, &at(after));
    assert_eq!(merged, result());
}

#[test]
fn idle_is_fifteen_minutes() {
    assert_eq!(IDLE_EVERY, Duration::from_secs(900));
    // Without the hook (and in release builds) the idle reads are 15 minutes apart.
    assert_eq!(TestHooks::default().quota_idle(), IDLE_EVERY);
}
