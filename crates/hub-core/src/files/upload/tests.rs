use serde_json::json;

use super::*;

fn body(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(map) => map,
        _ => unreachable!(),
    }
}

fn items(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| json!({"rel": format!("f{i}.txt"), "kind": "file", "size": 1}))
        .collect()
}

#[test]
fn a_plan_holds_at_most_5000_items() {
    let ok = parse_plan(&body(json!({"dest": "/x", "items": items(5000)}))).unwrap();
    assert_eq!(ok.items.len(), 5000);
    let e = parse_plan(&body(json!({"dest": "/x", "items": items(5001)}))).unwrap_err();
    assert_eq!(e.code, "BAD_REQUEST");
}

#[test]
fn a_plan_reads_each_item() {
    let plan = parse_plan(&body(json!({
        "dest": "/x",
        "items": [
            {"rel": "shots/a.png", "kind": "file", "size": 1024},
            {"rel": "empty", "kind": "dir", "size": 0},
        ],
    })))
    .unwrap();
    assert_eq!(plan.dest, "/x");
    assert_eq!(
        plan.items,
        vec![
            PlanItem {
                rel: "shots/a.png".into(),
                is_dir: false
            },
            PlanItem {
                rel: "empty".into(),
                is_dir: true
            },
        ]
    );
}

#[test]
fn a_bad_item_fails_the_plan() {
    for bad in [
        json!({"rel": "a//b", "kind": "file", "size": 1}),
        json!({"rel": "../x", "kind": "file", "size": 1}),
        json!({"rel": "a/./b", "kind": "file", "size": 1}),
        json!({"rel": "", "kind": "file", "size": 1}),
        json!({"rel": 1, "kind": "file", "size": 1}),
        json!({"kind": "file", "size": 1}),
        json!({"rel": "a", "kind": "link", "size": 1}),
        json!({"rel": "a", "size": 1}),
        json!({"rel": "a", "kind": "file", "size": -1}),
        json!({"rel": "a", "kind": "file", "size": 1.5}),
        json!({"rel": "a", "kind": "file"}),
        json!("a"),
    ] {
        let e = parse_plan(&body(json!({"dest": "/x", "items": [bad]}))).unwrap_err();
        assert_eq!(e.code, "BAD_REQUEST", "{bad}");
    }
    for bad in [
        json!({"items": []}),
        json!({"dest": 1, "items": []}),
        json!({"dest": "/x"}),
        json!({"dest": "/x", "items": {}}),
    ] {
        let e = parse_plan(&body(bad.clone())).unwrap_err();
        assert_eq!(e.code, "BAD_REQUEST", "{bad}");
    }
}

#[test]
fn paths_that_leave_the_folder_are_refused() {
    for rel in ["a", "a/b", "a b/.c", "..a/b.."] {
        assert!(rel_ok(rel), "{rel}");
    }
    for rel in ["", "/a", "a/", "a//b", ".", "..", "../x", "a/./b", "a/.."] {
        assert!(!rel_ok(rel), "{rel}");
    }
}

#[test]
fn every_part_of_a_target_is_made_usable() {
    assert_eq!(target(Os::Windows, "shots/a:b.png"), "shots/a_b.png");
    assert_eq!(target(Os::Windows, "CON/x."), "CON_/x_");
    assert_eq!(target(Os::Windows, "a?/b*/c"), "a_/b_/c");
    assert_eq!(target(Os::Linux, "shots/a:b.png"), "shots/a:b.png");
    assert_eq!(target(Os::Linux, "CON/x."), "CON/x.");
}
