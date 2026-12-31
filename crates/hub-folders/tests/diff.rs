#![cfg(feature = "testing")]

mod common;

use std::fs;

use common::*;
use serde_json::{Value, json};

const NONE: [&str; 0] = [];

fn shown(diff: &Value) -> (&str, Option<&str>) {
    assert!(
        diff["shown"] == "text" || diff["rows"] == json!([]),
        "{diff}"
    );
    (diff["shown"].as_str().unwrap(), diff["status"].as_str())
}

#[test]
fn a_new_file() {
    let w = world();
    let repo = w.repo("r");
    write(&repo, "sub/new.txt", "1\n2");
    let new = w.diff(&repo, "uncommitted", "sub/new.txt", None);
    assert_eq!(changed_rows(&new), ["add 1", "add 2"]);
    assert_eq!(new["rows"][0]["text"], "@@ -0,0 +1,2 @@");
    assert_eq!(shown(&new), ("text", Some("added")));
    run(&repo, &["add", "sub/new.txt"]);
    assert_eq!(w.diff(&repo, "uncommitted", "sub/new.txt", None), new);
}

#[test]
fn a_link_is_not_followed() {
    let w = world();
    let repo = w.repo("r");
    let outside = w.at("outside.txt");
    fs::write(&outside, "secret\n").unwrap();
    if !link(&outside, &repo.join("link")) {
        return;
    }
    let diff = w.diff(&repo, "uncommitted", "link", None);
    let changed = changed_rows(&diff);
    assert_eq!(changed.len(), 1, "{diff}");
    assert!(changed[0].ends_with("outside.txt"), "{diff}");
    assert!(!diff.to_string().contains("secret"));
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

#[test]
fn what_is_not_shown() {
    let w = world();
    let repo = w.repo("r");
    write(&repo, "binary", b"\0one");
    write(&repo, "runs.sh", "1\n");
    write(&repo, "moved.txt", "1\n2\n3\n");
    write(&repo, "same.txt", "1\n");
    write(&repo, "large.txt", "x\n");
    let inner = w.at("inner");
    init(&inner);
    set_up(&inner);
    commit(&inner);
    let allow = ["-c", "protocol.file.allow=always"];
    let add = ["submodule", "--quiet", "add", s(&inner), "module"];
    run(&repo, &[&allow[..], &add].concat());
    commit_all(&repo);
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    run(&repo, &["update-index", "--chmod=+x", "runs.sh"]);
    run(&repo, &["commit", "-q", "-m", "x"]);
    commit_file(&repo, "done.txt", "1\n");

    write(&repo, "binary", b"\0two");
    write(&repo, "new-binary", b"\0two");
    set_up(&repo.join("module"));
    commit(&repo.join("module"));
    write(&repo, "large.txt", "x".repeat(1024 * 1024 + 1));
    write(&repo, "new-large.txt", "x".repeat(1024 * 1024 + 1));
    write(&repo, "just-fits.txt", "x\n".repeat(9_999));
    write(&repo, "long.txt", "x\n".repeat(10_000));
    run(&repo, &["mv", "moved.txt", "renamed.txt"]);
    write(&repo, "empty.txt", "");
    write(&repo, "added-empty.txt", "");
    run(&repo, &["add", "added-empty.txt"]);

    let uncommitted = |path, from| w.diff(&repo, "uncommitted", path, from);
    for (path, how, status) in [
        ("binary", "binary", "modified"),
        ("new-binary", "binary", "added"),
        ("module", "binary", "modified"),
        ("large.txt", "tooLarge", "modified"),
        ("new-large.txt", "tooLarge", "added"),
        ("long.txt", "tooLarge", "added"),
        ("just-fits.txt", "text", "added"),
        ("empty.txt", "noLines", "added"),
        ("added-empty.txt", "noLines", "added"),
    ] {
        let diff = uncommitted(path, None);
        assert_eq!(shown(&diff), (how, Some(status)), "{path}");
    }
    let renamed = uncommitted("renamed.txt", Some("moved.txt"));
    assert_eq!(shown(&renamed), ("noLines", Some("renamed")));
    let mode = w.diff(&repo, "committed", "runs.sh", None);
    assert_eq!(shown(&mode), ("noLines", Some("modified")));
    for path in ["same.txt", "never.txt", "done.txt"] {
        assert_eq!(shown(&uncommitted(path, None)), ("none", None), "{path}");
    }
}

#[test]
fn the_status_is_that_of_changes() {
    let w = world();
    let repo = w.repo("r");
    for name in ["changed", "gone", "both", "still", "they-deleted"] {
        write(&repo, name, format!("{name}\n1\n"));
    }
    write(&repo, "moved", "1\n2\n3\n4\n5\n");
    write(&repo, "moved-only", "6\n7\n8\n");
    write(&repo, "binary", b"\0one");
    write(&repo, "large", "x\n");
    commit_all(&repo);
    run(&repo, &["checkout", "-q", "-b", "other"]);
    fs::remove_file(repo.join("they-deleted")).unwrap();
    commit_file(&repo, "both", "theirs\n");
    run(&repo, &["checkout", "-q", "main"]);
    write(&repo, "they-deleted", "ours\n");
    commit_file(&repo, "both", "ours\n");
    let merge = ["-C", s(&repo), "merge", "-q", "other"];
    let merged = std::process::Command::new(git()).args(merge).output();
    assert!(!merged.unwrap().status.success());
    write(&repo, "changed", "2\n");
    write(&repo, "new", "1\n");
    write(&repo, "staged", "9\n");
    run(&repo, &["add", "staged"]);
    fs::remove_file(repo.join("gone")).unwrap();
    run(&repo, &["mv", "moved", "renamed"]);
    write(&repo, "renamed", "1\n2\n3\n4\n5\n6\n");
    run(&repo, &["mv", "moved-only", "renamed-only"]);
    write(&repo, "binary", b"\0two");
    write(&repo, "large", "x\n".repeat(600_000));

    let changes = w.changes(&repo);
    let files = changes["uncommitted"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 10, "{changes}");
    for file in files {
        let path = file["path"].as_str().unwrap();
        let diff = w.diff(&repo, "uncommitted", path, file["from"].as_str());
        assert_eq!(diff["status"], file["status"], "{path}");
    }
    let kept = w.diff(&repo, "uncommitted", "they-deleted", None);
    assert_eq!(shown(&kept), ("noLines", Some("modified")));
    let same = w.diff(&repo, "uncommitted", "still", None);
    assert_eq!(shown(&same), ("none", None));
    assert_eq!(changed_rows(&same), NONE);
}

#[test]
fn a_new_file_in_the_place_of_a_moved_one() {
    let w = world();
    let repo = w.repo("r");
    commit_file(&repo, "a.txt", "1\n2\n3\n");
    run(&repo, &["mv", "a.txt", "b.txt"]);
    write(&repo, "a.txt", "moved to b.txt\n");
    let listed = files(&w.changes(&repo)["uncommitted"]);
    let expected = ["added a.txt +1 -0", "renamed b.txt +0 -0 from a.txt"];
    assert_eq!(listed, expected);
    let new = w.diff(&repo, "uncommitted", "a.txt", None);
    assert_eq!(shown(&new), ("text", Some("added")));
    assert_eq!(changed_rows(&new), ["add moved to b.txt"]);
}
