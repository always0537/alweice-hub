use serde_json::json;

use super::*;

#[test]
fn a_star_is_every_item() {
    let value = json!({ "a": [{ "b": 1 }, { "c": 2 }, { "b": [3, 4] }] });
    assert_eq!(pick(&value, "/a/*/b"), [&json!(1), &json!([3, 4])]);
    assert_eq!(pick(&value, "/a/0/b"), [&json!(1)]);
    assert!(pick(&value, "/a/*/x").is_empty() && pick(&value, "/x/*").is_empty());
}

#[test]
fn the_first_line_is_the_first_with_words() {
    assert_eq!(
        first_line("\n  Mei Lin \r\nLead"),
        Some("Mei Lin".to_string())
    );
    assert_eq!(first_line(" \n"), None);
}

#[test]
fn arguments_are_filled_with_what_was_kept() {
    let Value::Object(args) = json!({ "id": "{cloudId}", "n": 1, "text": "a {b}" }) else {
        unreachable!()
    };
    assert_eq!(filled(&args, &BTreeMap::new()), None);
    let kept = BTreeMap::from([("cloudId".to_string(), json!("c"))]);
    let expected = json!({ "id": "c", "n": 1, "text": "a {b}" });
    assert_eq!(filled(&args, &kept), Some(expected));
}
