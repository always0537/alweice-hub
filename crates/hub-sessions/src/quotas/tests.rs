use std::collections::HashMap;
use std::time::Duration;

use hub_agent_base::quota::{ExtraUsage, MAIN_GROUP, Quota, QuotaGroup, QuotaWindow};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{merge_query, merge_turn};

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
    let merged = merge_turn(None, &[window("5h", 1500)], None);
    assert_eq!(
        serde_json::to_value(&merged).unwrap(),
        json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
            {"id": "5h", "label": "5h", "usedBp": 1500, "resetsAt": 1_796_979_600}
        ]}]})
    );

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

    let current = quota(vec![group(
        MAIN_GROUP,
        vec![window("5h", 1500), window("7d", 8600)],
    )]);
    let merged = merge_turn(Some(current), &[window("7d", 9000)], None);
    assert_eq!(shape(&merged), json!([["main", "5h=1500", "7d=9000"]]));

    let current = quota(vec![group(MAIN_GROUP, vec![window("7d", 8600)])]);
    let merged = merge_turn(Some(current), &[window("5h", 100)], None);
    assert_eq!(shape(&merged), json!([["main", "7d=8600", "5h=100"]]));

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

    let merged = merge_query(Some(&current), result(), t0, &at(after));
    assert_eq!(
        shape(&merged),
        json!([["main", "5h=4200", "7d=2000", "model:Fable=0"]])
    );

    let merged = merge_query(Some(&current), result(), t0, &at(before));
    assert_eq!(
        shape(&merged),
        json!([["main", "5h=1000", "7d=2000", "model:Fable=0"]])
    );

    let merged = merge_query(Some(&current), result(), t0, &at(t0));
    assert_eq!(shape(&merged)[0][1], "5h=1000");

    let merged = merge_query(None, result(), t0, &at(after));
    assert_eq!(merged, result());

    let other = quota(vec![group("x", vec![window("7d", 1)])]);
    let merged = merge_query(Some(&current), other, t0, &at(after));
    assert_eq!(shape(&merged), json!([["main", "5h=4200"], ["x", "7d=1"]]));
    assert_eq!(merged.groups[0].label, None);
    assert_eq!(merged.groups[0].title, None);

    let partial = quota(vec![group(MAIN_GROUP, vec![window("7d", 2000)])]);
    let merged = merge_query(Some(&current), partial, t0, &at(after));
    assert_eq!(shape(&merged), json!([["main", "7d=2000", "5h=4200"]]));

    let current = quota(vec![group(MAIN_GROUP, vec![window("7d", 1900)])]);
    let merged = merge_query(Some(&current), result(), t0, &at(after));
    assert_eq!(merged, result());
}

#[test]
fn what_is_known_of_extra_usage_is_merged() {
    let extra = |available, spending_until| {
        Some(ExtraUsage {
            available,
            spending_until,
        })
    };
    let main = |used_bp, extra| Quota {
        extra,
        ..quota(vec![group(MAIN_GROUP, vec![window("5h", used_bp)])])
    };

    let known = || Some(main(1000, extra(true, None)));
    let five = [window("5h", 2000)];
    assert_eq!(merge_turn(known(), &five, None).extra, extra(true, None));
    let merged = merge_turn(known(), &[], extra(true, Some(9)));
    assert_eq!(merged.extra, extra(true, Some(9)));
    assert_eq!(shape(&merged), json!([["main", "5h=1000"]]));
    assert!(
        merge_turn(None, &[], extra(true, Some(9)))
            .groups
            .is_empty()
    );

    let spending = main(10_000, extra(true, Some(9)));
    let read = |used_bp, extra| {
        merge_query(
            Some(&spending),
            main(used_bp, extra),
            Instant::now(),
            &HashMap::new(),
        )
        .extra
    };
    assert_eq!(read(10_000, extra(true, None)), extra(true, Some(9)));
    assert_eq!(read(200, extra(true, None)), extra(true, None));
    assert_eq!(read(200, None), extra(true, Some(9)));
}
