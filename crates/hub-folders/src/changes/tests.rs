use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::diff::GroupName;
use crate::rig::{Rig, add_submodule, merge_fails, pushed, unpushed};
use crate::testing::{
    changed_rows, commit_all, commit_file, files, git, init, link, run, s, set_up, state_of,
    worktree, write,
};

const NONE: [&str; 0] = [];

#[tokio::test]
async fn both_groups_have_it() {
    let rig = Rig::new();
    let repo = rig.repo();
    commit_file(&repo, "a.txt", "1\n");
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "a.txt", "1\n2\n");
    write(&repo, "a.txt", "1\n2\n3\n4\n");
    let seen = rig.changes(&repo).await;
    assert_eq!(files(&seen["committed"]), ["modified a.txt +1 -0"]);
    assert_eq!(files(&seen["uncommitted"]), ["modified a.txt +2 -0"]);
}

#[tokio::test]
async fn odd_files() {
    let rig = Rig::new();
    let repo = rig.repo();
    for name in [
        "staged-and-more",
        "back-again",
        "both",
        "to-link",
        "cached",
        "they-deleted",
    ] {
        write(&repo, name, "1\n");
    }
    write(&repo, "moved", "1\n2\n3\n");
    write(&repo, "binary", b"\0one");
    add_submodule(&repo, "module", &"1".repeat(40));
    commit_all(&repo);

    run(&repo, &["checkout", "-q", "-b", "other"]);
    fs::remove_file(repo.join("they-deleted")).unwrap();
    commit_file(&repo, "both", "theirs\n");
    run(&repo, &["checkout", "-q", "main"]);
    write(&repo, "they-deleted", "ours\n");
    commit_file(&repo, "both", "ours\n");
    merge_fails(&repo, &["merge", "-q", "other"]);

    write(&repo, "staged-and-more", "1\n2\n");
    write(&repo, "back-again", "2\n");
    write(&repo, "added-and-gone", "1\n");
    run(
        &repo,
        &["add", "staged-and-more", "back-again", "added-and-gone"],
    );
    write(&repo, "staged-and-more", "1\n2\n3\n");
    write(&repo, "back-again", "1\n");
    fs::remove_file(repo.join("added-and-gone")).unwrap();
    let target = rig.at("to-link-target");
    fs::write(&target, "to-link").unwrap();
    let blob = run(&repo, &["hash-object", "-w", s(&target)]);
    let as_link = format!("120000,{blob},to-link");
    run(&repo, &["update-index", "--cacheinfo", &as_link]);
    fs::remove_file(repo.join("to-link")).unwrap();
    let linked = link(&repo.join("both"), &repo.join("to-link"));
    run(&repo, &["rm", "-q", "--cached", "cached"]);
    fs::rename(repo.join("moved"), repo.join("moved-by-hand")).unwrap();
    run(&repo, &["add", "moved-by-hand"]);
    add_submodule(&repo, "module", &"2".repeat(40));
    write(&repo, "binary", b"\0two");
    write(&repo, "large", "x\n".repeat(600_000));
    write(&repo, "nested/.git/HEAD", "ref: refs/heads/main\n");
    for folder in ["objects", "refs"] {
        fs::create_dir(repo.join("nested/.git").join(folder)).unwrap();
    }

    let mut expected = vec![
        "modified binary +null -null",
        "modified both +4 -0",
        "deleted cached +0 -1",
        "added large +null -null",
        "modified module +null -null",
        "renamed moved-by-hand +0 -0 from moved",
        "added nested +null -null",
        "modified staged-and-more +2 -0",
        "modified they-deleted +0 -0",
    ];
    if linked {
        expected.push("modified to-link +1 -1");
    }
    let uncommitted = files(&rig.changes(&repo).await["uncommitted"]);
    let uncommitted: Vec<_> = uncommitted
        .iter()
        .filter(|file| linked || !file.contains("to-link"))
        .collect();
    assert_eq!(uncommitted, expected);
}

#[tokio::test]
async fn a_repo_without_a_commit() {
    let rig = Rig::new();
    let empty = rig.at("empty");
    init(&empty);
    set_up(&empty);
    write(&empty, "staged.txt", "1\n");
    run(&empty, &["add", "staged.txt"]);
    write(&empty, "new.txt", "1\n2\n");
    let seen = rig.changes(&empty).await;
    let both = ["added new.txt +2 -0", "added staged.txt +1 -0"];
    assert_eq!(files(&seen["uncommitted"]), both);
    for field in ["committed", "ahead", "behind", "head"] {
        assert_eq!(seen[field], Value::Null, "{field}");
    }
}

#[tokio::test]
async fn a_worktree_and_its_repo_without_a_branch() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    let first = commit_file(&repo, "a.txt", "1\n");
    let tree = rig.at("tree");
    worktree(&repo, &tree, "fix");
    write(&tree, "only-here.txt", "1\n");
    let seen = rig.changes(&tree).await;
    assert_eq!(files(&seen["uncommitted"]), ["added only-here.txt +1 -0"]);
    assert_eq!(seen["branch"], "fix");
    assert_eq!(seen["root"], json!(tree));

    run(&repo, &["checkout", "-q", "--detach"]);
    let seen = rig.changes(&repo).await;
    assert_eq!(files(&seen["uncommitted"]), NONE);
    assert_eq!(seen["branch"], Value::Null);
    assert_eq!(seen["head"], first[..7]);
    assert_eq!(unpushed(&seen), (None, None));
    assert_eq!(files(&seen["committed"]), ["added a.txt +1 -0"]);
}

#[tokio::test]
async fn in_the_middle_of_a_rebase() {
    let rig = Rig::new();
    let repo = rig.repo();
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "a.txt", "here\n");
    run(&repo, &["checkout", "-q", "main"]);
    commit_file(&repo, "a.txt", "there\n");
    merge_fails(&repo, &["rebase", "-q", "main", "fix"]);
    let seen = rig.changes(&repo).await;
    assert_eq!(seen["branch"], Value::Null);
    let conflict = files(&seen["uncommitted"]);
    assert!(conflict[0].starts_with("modified a.txt "), "{conflict:?}");
}

#[tokio::test]
async fn what_the_branch_committed() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "mine.txt", "1\n");
    run(&repo, &["checkout", "-q", "main"]);
    commit_file(&repo, "theirs.txt", "1\n");
    pushed(&repo, "main", "origin/main");
    run(&repo, &["checkout", "-q", "fix"]);
    let seen = rig.changes(&repo).await;
    assert_eq!(files(&seen["committed"]), ["added mine.txt +1 -0"]);
    assert_eq!(files(&seen["uncommitted"]), NONE);
    assert_eq!(seen["target"], "main");
}

#[tokio::test]
async fn a_copy_is_a_new_file() {
    let rig = Rig::new();
    let repo = rig.repo();
    let old = "1\n2\n3\n4\n5\n6\n";
    commit_file(&repo, "a.txt", old);
    write(&repo, "a.txt", format!("{old}7\n"));
    write(&repo, "b.txt", old);
    run(&repo, &["add", "a.txt", "b.txt"]);
    for setting in ["diff.renames", "status.renames"] {
        run(&repo, &["config", setting, "copies"]);
        let listed = files(&rig.changes(&repo).await["uncommitted"]);
        let expected = ["modified a.txt +1 -0", "added b.txt +6 -0"];
        assert_eq!(listed, expected, "{setting}");
        let copy = rig.uncommitted(&repo, "b.txt").await;
        assert_eq!(copy["status"], "added", "{setting}");
        run(&repo, &["config", "--unset", setting]);
    }
}

#[tokio::test]
async fn a_file_is_moved_to_one_place_only() {
    let rig = Rig::new();
    let repo = rig.repo();
    let lines = |numbers: std::ops::Range<u32>| -> String {
        numbers.map(|number| format!("{number}\n")).collect()
    };
    commit_file(&repo, "old", &lines(0..20));
    run(&repo, &["mv", "old", "changed"]);
    write(&repo, "same", lines(0..20));
    run(&repo, &["add", "same"]);
    write(&repo, "changed", lines(0..14) + &lines(50..56));
    let listed = files(&rig.changes(&repo).await["uncommitted"]);
    let expected = ["added changed +20 -0", "renamed same +0 -0 from old"];
    assert_eq!(listed, expected);
    let changed = rig.uncommitted(&repo, "changed").await;
    assert_eq!(changed["status"], "added");
    assert_eq!(changed_rows(&changed).len(), 20);
}

fn text(seed: usize) -> String {
    (0..12).map(|i| format!("{seed} {i}\n")).collect()
}

fn by_hand(repo: &Path, from: &str, to: &str) {
    fs::rename(repo.join(from), repo.join(to)).unwrap();
}

fn staged(repo: &Path, from: &str, to: &str) {
    run(repo, &["mv", "-f", from, to]);
}

fn git_says(repo: &Path, args: &[&str]) -> String {
    let args = [&["-C", s(repo)], args].concat();
    let told = std::process::Command::new(git()).args(args).output();
    String::from_utf8(told.unwrap().stdout).unwrap()
}

async fn assert_listed_as_git_does(moves: impl Fn(&Path)) {
    let rig = Rig::new();
    let repo = rig.repo();
    for (seed, file) in ["a", "b", "c"].iter().enumerate() {
        write(&repo, file, text(seed));
    }
    commit_all(&repo);
    moves(&repo);
    let listed = files(&rig.changes(&repo).await["uncommitted"]);
    let listed: BTreeSet<_> = listed
        .iter()
        .map(|file| {
            let words: Vec<_> = file.split(' ').collect();
            let from = words
                .get(5)
                .map_or(String::new(), |from| format!("{from}>"));
            format!("{} {from}{}", words[0][..1].to_uppercase(), words[1])
        })
        .collect();
    let told = git_says(&repo, &["diff", "-M", "--name-status", "HEAD"]);
    let mut expected: BTreeSet<_> = told
        .lines()
        .map(|line| {
            let words: Vec<_> = line.split('\t').collect();
            format!("{} {}", &words[0][..1], words[1..].join(">"))
        })
        .collect();
    for path in git_says(&repo, &["ls-files", "--others"]).lines() {
        let is_out_of_the_index_only = expected.contains(&format!("D {path}"));
        if !is_out_of_the_index_only {
            expected.insert(format!("A {path}"));
        }
    }
    assert_eq!(listed, expected);
}

#[tokio::test]
async fn a_moved_file_replaced_by_another_is_listed_as_git_does() {
    assert_listed_as_git_does(|repo| {
        staged(repo, "a", "x");
        by_hand(repo, "c", "x");
    })
    .await;
}

#[tokio::test]
async fn a_file_moved_twice_is_listed_as_git_does() {
    assert_listed_as_git_does(|repo| {
        by_hand(repo, "a", "b");
        staged(repo, "b", "d");
    })
    .await;
}

#[tokio::test]
async fn two_files_swapped_are_listed_as_git_does() {
    assert_listed_as_git_does(|repo| {
        staged(repo, "a", "x");
        staged(repo, "b", "a");
        by_hand(repo, "x", "b");
    })
    .await;
}

#[tokio::test]
async fn a_moved_file_rewritten_is_listed_as_git_does() {
    assert_listed_as_git_does(|repo| {
        staged(repo, "a", "x");
        write(repo, "x", text(9));
    })
    .await;
}

#[tokio::test]
async fn reading_changes_nothing() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    commit_file(&repo, "a.txt", "1\n");
    commit_file(&repo, "b.txt", "1\n");
    write(&repo, "a.txt", "2\n");
    hub_platform::set_modified(&repo.join("b.txt"), 1_600_000_000_000).unwrap();
    write(&repo, "new.txt", "1\n");
    let before = state_of(&repo);
    rig.changes(&repo).await;
    for (group, path) in [
        (GroupName::Uncommitted, "a.txt"),
        (GroupName::Uncommitted, "b.txt"),
        (GroupName::Uncommitted, "new.txt"),
        (GroupName::Committed, "a.txt"),
    ] {
        rig.diff(&repo, group, path).await;
    }
    assert_eq!(state_of(&repo), before);
    run(&repo, &["status"]);
    assert_ne!(state_of(&repo), before);
}

fn group(count: usize, is_cut: bool) -> Group {
    let file = |i| ChangedFile {
        path: format!("{i:03}.txt"),
        from: None,
        status: Change::Added,
        added: Some(0),
        removed: Some(0),
        kind: Kind::Tracked,
    };
    Group {
        files: (0..count).map(file).collect(),
        is_cut,
    }
}

#[tokio::test]
async fn at_most_500_files_are_listed() {
    let rig = Rig::new();
    let reader = rig.reader(&rig.at("")).await;
    for (count, is_cut, shown, more) in [
        (500, false, 500, Some(0)),
        (501, false, 500, Some(1)),
        (501, true, 500, None),
        (3, true, 3, None),
    ] {
        let listed = listed(&reader, group(count, is_cut)).await.unwrap();
        assert_eq!((listed.files.len(), listed.more), (shown, more));
    }
}

#[tokio::test]
async fn how_many_more_is_not_known_when_what_git_says_is_cut_off() {
    let mut rig = Rig::new();
    rig.state.limits.output = 400;
    let repo = rig.repo();
    for i in 0..100 {
        write(&repo, &format!("{i}.txt"), "");
    }
    let uncommitted = rig.changes(&repo).await["uncommitted"].take();
    let listed = uncommitted["files"].as_array().unwrap().len();
    assert!((1..100).contains(&listed), "{listed}");
    assert_eq!(uncommitted["more"], Value::Null);
}
