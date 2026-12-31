#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::{Value, json};

fn shown(diff: &Value) -> (&str, Option<&str>) {
    assert!(
        diff["shown"] == "text" || diff["rows"] == json!([]),
        "{diff}"
    );
    (diff["shown"].as_str().unwrap(), diff["status"].as_str())
}

#[test]
fn a_folder_behind_a_link_is_not_read() {
    let w = world();
    let repo = w.repo("r");
    let outside = w.at("outside");
    write(&outside, "deep/secret.txt", "secret\n");
    write(&repo, "sub/mine.txt", "1\n");
    let at = repo.join("sub/linked");
    if cfg!(windows) {
        junction(&outside, &at);
    } else {
        assert!(link(&outside, &at));
    }
    let listed = files(&w.changes(&repo)["uncommitted"]);
    let expected = ["added sub/linked +1 -0", "added sub/mine.txt +1 -0"];
    assert_eq!(listed, expected);
    let diff = w.diff(&repo, "uncommitted", "sub/linked", None);
    assert_eq!(shown(&diff), ("text", Some("added")));
    assert!(changed_rows(&diff)[0].ends_with("outside"), "{diff}");
    let behind = w.diff(&repo, "uncommitted", "sub/linked/deep/secret.txt", None);
    assert_eq!(shown(&behind), ("none", None));
}
