use std::fs;
use std::time::Duration;

use super::*;
use crate::reader::Deadline;
use crate::testing::{commit, git, init, sh};

#[test]
fn paths_that_lead_out() {
    for path in ["a.txt", "a/b c/..d", ":(top)x", "*", "中/x:y"] {
        assert!(is_inside(path), "{path}");
    }
    for path in [
        "",
        ".",
        "..",
        "a/../b",
        "a\\..\\b",
        "/a",
        "\\a",
        "\\\\srv\\a",
        "C:\\a",
        "c:a",
        "a//b",
        "a/",
        "a\0b",
    ] {
        assert!(!is_inside(path), "{path:?}");
    }
}

#[tokio::test]
async fn a_name_is_not_a_pattern() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    init(&root);
    let names = ["[ab].txt", "a.txt"];
    let write = |text: &str| {
        for name in names {
            fs::write(root.join(name), text).unwrap();
        }
    };
    write("old\n");
    sh(&["-C", root.to_str().unwrap(), "add", "."]);
    commit(&root);
    write("newer\n");

    let deadline = Deadline::after(Duration::from_secs(60));
    let reader = Reader::new(git(), root.clone(), deadline, PATCH_LIMIT).await;
    let reader = reader.unwrap();
    let status = status::read(&reader).await.unwrap();
    let base = base_of_uncommitted(&reader, &status).await.unwrap();
    let group = uncommitted(&reader, &status, &base).await.unwrap();
    let mut files = group.files.iter();
    let file = files.find(|file| file.path == names[0]).unwrap();
    let patch = read_patch(&reader, &[base], file).await.unwrap().unwrap();
    let patch = String::from_utf8(patch).unwrap();
    assert_eq!(patch.matches("diff --git ").count(), 1, "{patch}");
    assert!(patch.contains("b/[ab].txt"), "{patch}");
}
