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

mod of_the_state {
    use serde_json::{Value, json};

    use super::*;
    use crate::rig::{Rig, add_submodule, merge_fails};
    use crate::testing::{changed_rows, commit_all, commit_file, files, link, run, write};

    const NONE: [&str; 0] = [];

    fn shown(diff: &Value) -> (&str, Option<&str>) {
        assert!(
            diff["shown"] == "text" || diff["rows"] == json!([]),
            "{diff}"
        );
        (diff["shown"].as_str().unwrap(), diff["status"].as_str())
    }

    #[tokio::test]
    async fn a_new_file() {
        let rig = Rig::new();
        let repo = rig.repo();
        write(&repo, "sub/new.txt", "1\n2");
        let new = rig.uncommitted(&repo, "sub/new.txt").await;
        assert_eq!(changed_rows(&new), ["add 1", "add 2"]);
        assert_eq!(new["rows"][0]["text"], "@@ -0,0 +1,2 @@");
        assert_eq!(shown(&new), ("text", Some("added")));
        run(&repo, &["add", "sub/new.txt"]);
        assert_eq!(rig.uncommitted(&repo, "sub/new.txt").await, new);
    }

    #[tokio::test]
    async fn a_link_is_not_followed() {
        let rig = Rig::new();
        let repo = rig.repo();
        let outside = rig.at("outside.txt");
        fs::write(&outside, "secret\n").unwrap();
        if !link(&outside, &repo.join("link")) {
            return;
        }
        let diff = rig.uncommitted(&repo, "link").await;
        let changed = changed_rows(&diff);
        assert_eq!(changed.len(), 1, "{diff}");
        assert!(changed[0].ends_with("outside.txt"), "{diff}");
        assert!(!diff.to_string().contains("secret"));
    }

    #[tokio::test]
    async fn a_new_file_in_the_place_of_a_moved_one() {
        let rig = Rig::new();
        let repo = rig.repo();
        commit_file(&repo, "a.txt", "1\n2\n3\n");
        run(&repo, &["mv", "a.txt", "b.txt"]);
        write(&repo, "a.txt", "moved to b.txt\n");
        let listed = files(&rig.changes(&repo).await["uncommitted"]);
        let expected = ["added a.txt +1 -0", "renamed b.txt +0 -0 from a.txt"];
        assert_eq!(listed, expected);
        let new = rig.uncommitted(&repo, "a.txt").await;
        assert_eq!(shown(&new), ("text", Some("added")));
        assert_eq!(changed_rows(&new), ["add moved to b.txt"]);
    }

    #[tokio::test]
    async fn a_new_file_that_is_not_shown() {
        let rig = Rig::new();
        let folder = rig.at("");
        let git = rig.reader(&folder).await;
        for (name, content, how) in [
            ("binary", b"\0two".to_vec(), "binary"),
            ("large.txt", b"x".repeat(1024 * 1024 + 1), "tooLarge"),
            ("long.txt", b"x\n".repeat(10_000), "tooLarge"),
            ("just-fits.txt", b"x\n".repeat(9_999), "text"),
            ("empty.txt", Vec::new(), "noLines"),
        ] {
            fs::write(folder.join(name), content).unwrap();
            let file = ChangedFile {
                path: name.to_string(),
                from: None,
                status: Change::Added,
                added: None,
                removed: None,
                kind: Kind::Untracked,
            };
            let diff = json!(read_untracked(&git, file).await.unwrap());
            assert_eq!(shown(&diff), (how, Some("added")), "{name}");
        }
    }

    #[tokio::test]
    async fn a_changed_file_that_is_not_shown() {
        let rig = Rig::new();
        let repo = rig.repo();
        write(&repo, "binary", b"\0one");
        write(&repo, "moved.txt", "1\n2\n3\n");
        write(&repo, "large.txt", "x\n");
        add_submodule(&repo, "module", &"1".repeat(40));
        commit_all(&repo);
        write(&repo, "binary", b"\0two");
        write(&repo, "large.txt", "x".repeat(1024 * 1024 + 1));
        add_submodule(&repo, "module", &"2".repeat(40));
        run(&repo, &["mv", "moved.txt", "renamed.txt"]);
        write(&repo, "added-empty.txt", "");
        run(&repo, &["add", "added-empty.txt"]);
        for (path, how, status) in [
            ("binary", "binary", "modified"),
            ("module", "binary", "modified"),
            ("large.txt", "tooLarge", "modified"),
            ("added-empty.txt", "noLines", "added"),
            ("renamed.txt", "noLines", "renamed"),
        ] {
            let diff = rig.uncommitted(&repo, path).await;
            assert_eq!(shown(&diff), (how, Some(status)), "{path}");
        }
    }

    #[tokio::test]
    async fn a_file_that_did_not_change_in_the_group_asked_for() {
        let rig = Rig::new();
        let repo = rig.repo();
        write(&repo, "runs.sh", "1\n");
        write(&repo, "same.txt", "1\n");
        commit_all(&repo);
        run(&repo, &["checkout", "-q", "-b", "fix"]);
        run(&repo, &["update-index", "--chmod=+x", "runs.sh"]);
        run(&repo, &["commit", "-q", "-m", "x"]);
        commit_file(&repo, "done.txt", "1\n");
        let mode = rig.diff(&repo, GroupName::Committed, "runs.sh").await;
        assert_eq!(shown(&mode), ("noLines", Some("modified")));
        for path in ["same.txt", "never.txt", "done.txt"] {
            let diff = rig.uncommitted(&repo, path).await;
            assert_eq!(shown(&diff), ("none", None), "{path}");
        }
    }

    #[tokio::test]
    async fn the_status_is_that_of_changes() {
        let rig = Rig::new();
        let repo = rig.repo();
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
        merge_fails(&repo, &["merge", "-q", "other"]);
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

        let changes = rig.changes(&repo).await;
        let files = changes["uncommitted"]["files"].as_array().unwrap();
        assert_eq!(files.len(), 10, "{changes}");
        let git = rig.reader(&repo).await;
        let diff_of = async |path: &str| {
            let (group, path) = (GroupName::Uncommitted, path.to_string());
            json!(read(&git, &Asked { group, path }).await.unwrap())
        };
        for file in files {
            let path = file["path"].as_str().unwrap();
            assert_eq!(diff_of(path).await["status"], file["status"], "{path}");
        }
        let kept = diff_of("they-deleted").await;
        assert_eq!(shown(&kept), ("noLines", Some("modified")));
        let same = diff_of("still").await;
        assert_eq!(shown(&same), ("none", None));
        assert_eq!(changed_rows(&same), NONE);
    }
}
