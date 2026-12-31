use std::path::Path;

use serde_json::Value;

use super::*;
use crate::rig::{Rig, add_own_remote, pushed, unpushed};
use crate::status;
use crate::testing::{commit_file, files, run};

async fn ahead_and_behind(git: &Reader) -> (Option<u64>, Option<u64>) {
    let status = status::read(git).await.unwrap();
    let compared = read(git, status.branch.as_deref()).await.unwrap();
    let Unpushed { ahead, behind } = compared.unpushed(git, &status).await.unwrap();
    (ahead, behind)
}

fn start_branch(repo: &Path, args: &[&str]) {
    run(repo, &[&["checkout", "-q", "-b"], args].concat());
}

#[tokio::test]
async fn a_branch_whose_upstream_is_main() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    let git = rig.reader(&repo).await;
    start_branch(&repo, &["fix", "--track", "origin/main"]);
    commit_file(&repo, "1.txt", "1\n");
    assert_eq!(ahead_and_behind(&git).await, (Some(1), None));

    pushed(&repo, "HEAD", "origin/fix");
    commit_file(&repo, "2.txt", "1\n");
    commit_file(&repo, "3.txt", "1\n");
    let without_u = ahead_and_behind(&git).await;
    assert_eq!(without_u, (Some(2), Some(0)));
}

#[tokio::test]
async fn a_branch_with_an_upstream_of_another_name() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    let git = rig.reader(&repo).await;
    start_branch(&repo, &["theirs"]);
    commit_file(&repo, "1.txt", "1\n");
    pushed(&repo, "HEAD", "origin/elsewhere");
    start_branch(&repo, &["fix", "main"]);
    let upstream = "--set-upstream-to=origin/elsewhere";
    run(&repo, &["branch", "-q", upstream]);
    commit_file(&repo, "2.txt", "1\n");
    assert_eq!(ahead_and_behind(&git).await, (Some(1), Some(1)));
}

#[tokio::test]
async fn a_branch_never_pushed_or_whose_record_is_gone() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    let git = rig.reader(&repo).await;
    start_branch(&repo, &["never", "main"]);
    commit_file(&repo, "1.txt", "1\n");
    assert_eq!(ahead_and_behind(&git).await, (Some(1), None));

    pushed(&repo, "HEAD", "origin/never");
    run(&repo, &["branch", "-q", "--set-upstream-to=origin/never"]);
    assert_eq!(ahead_and_behind(&git).await, (Some(0), Some(0)));
    run(&repo, &["update-ref", "-d", "refs/remotes/origin/never"]);
    assert_eq!(ahead_and_behind(&git).await, (Some(1), None));
}

#[tokio::test]
async fn on_the_main_branch() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    commit_file(&repo, "a.txt", "1\n");
    commit_file(&repo, "b.txt", "1\n");
    let seen = rig.changes(&repo).await;
    let two = ["added a.txt +1 -0", "added b.txt +1 -0"];
    assert_eq!(files(&seen["committed"]), two);
    assert_eq!(unpushed(&seen), (Some(2), Some(0)));
}

#[tokio::test]
async fn on_the_main_branch_without_a_remote() {
    let rig = Rig::new();
    let repo = rig.repo();
    commit_file(&repo, "a.txt", "1\n");
    let seen = rig.changes(&repo).await;
    assert_eq!(seen["target"], "main");
    assert_eq!(seen["committed"], Value::Null);
}

#[tokio::test]
async fn the_main_branch_is_main_or_master() {
    let rig = Rig::new();
    let repo = rig.repo();
    start_branch(&repo, &["fix"]);
    commit_file(&repo, "a.txt", "1\n");
    for main in ["main", "master"] {
        if main == "master" {
            run(&repo, &["branch", "-q", "-m", "main", main]);
        }
        let seen = rig.changes(&repo).await;
        assert_eq!(seen["target"], main);
        assert_eq!(files(&seen["committed"]), ["added a.txt +1 -0"]);
        assert_eq!(unpushed(&seen), (Some(1), None));
    }
}

#[tokio::test]
async fn the_main_branch_is_the_one_the_only_remote_names() {
    let rig = Rig::new();
    let repo = rig.repo();
    add_own_remote(&repo, "company");
    pushed(&repo, "HEAD", "company/trunk");
    pushed(&repo, "HEAD", "company/main");
    commit_file(&repo, "a.txt", "1\n");
    start_branch(&repo, &["fix"]);
    assert_eq!(rig.changes(&repo).await["target"], "main");
    run(&repo, &["remote", "set-head", "company", "trunk"]);
    let seen = rig.changes(&repo).await;
    assert_eq!(seen["target"], "trunk");
    assert_eq!(files(&seen["committed"]), ["added a.txt +1 -0"]);
}

#[tokio::test]
async fn a_repo_without_a_main_branch() {
    let rig = Rig::new();
    let repo = rig.repo();
    run(&repo, &["branch", "-q", "-m", "work"]);
    let seen = rig.changes(&repo).await;
    for field in ["target", "committed", "ahead", "behind"] {
        assert_eq!(seen[field], Value::Null, "{field}");
    }
}
