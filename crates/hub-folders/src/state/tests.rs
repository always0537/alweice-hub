use std::fs;
use std::time::Duration;

use hub_platform::testing::{CliScript, write_recording_cli};
use serde_json::{Value, json};

use super::*;
use crate::rig::{Rig, add_own_remote, pushed};
use crate::testing::{add_settings, commit_file, run, s, worktree};

fn slashed(path: &Path) -> String {
    s(path).replace('\\', "/")
}

#[tokio::test]
async fn a_remote_is_asked_once_for_a_repo_and_its_worktree() {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    let tree = rig.at("tree");
    worktree(&repo, &tree, "fix");
    let (log, gate) = (rig.at("log"), rig.at("gate"));
    let answers = |then: &str| {
        let program = format!("echo x >> '{}'; {then}", slashed(&log));
        run(&repo, &["config", "remote.origin.uploadpack", &program]);
    };
    let asked = || {
        let log = fs::read_to_string(&log).unwrap_or_default();
        log.lines().count()
    };
    answers("git-upload-pack");
    assert_eq!(rig.fetch(&repo).await, None);
    assert_eq!(asked(), 1);
    rig.clock.advance(29);
    assert_eq!(rig.fetch(&tree).await, None);
    assert_eq!(asked(), 1);

    rig.clock.advance(1);
    let wait = format!("while [ ! -e '{}' ]; do sleep 0.05; done", slashed(&gate));
    answers(&format!("{wait}; git-upload-pack"));
    let gate_opens = async {
        while asked() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        fs::write(&gate, "").unwrap();
    };
    let both = tokio::join!(rig.fetch(&repo), rig.fetch(&tree), gate_opens);
    assert_eq!(both, (None, None, ()));
    assert_eq!(asked(), 2);
}

async fn assert_kept_when_deleted_at_the_remote(settings_of_the_branch: &str) {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "a.txt", "1\n");
    pushed(&repo, "HEAD", "origin/fix");
    let not_there = "[uploadpack]\n hideRefs = refs/heads/fix\n[fetch]\n prune = true\n";
    add_settings(&repo, not_there);
    add_settings(&repo, settings_of_the_branch);
    assert_eq!(rig.fetch(&repo).await, None);
    run(&repo, &["rev-parse", "refs/remotes/origin/fix"]);
    assert_eq!(rig.changes(&repo).await["ahead"], 0);
}

#[tokio::test]
async fn a_tracked_branch_deleted_at_the_remote_keeps_its_record() {
    let tracked = "[branch \"fix\"]\n remote = origin\n merge = refs/heads/fix\n";
    assert_kept_when_deleted_at_the_remote(tracked).await;
}

#[tokio::test]
async fn an_untracked_branch_deleted_at_the_remote_keeps_its_record() {
    assert_kept_when_deleted_at_the_remote("").await;
}

struct TwoRemotes {
    rig: Rig,
    of_origin: PathBuf,
    of_company: PathBuf,
}

fn two_remotes_and_news_of_company() -> TwoRemotes {
    let rig = Rig::new();
    let repo = rig.pushed_repo();
    add_own_remote(&repo, "company");
    pushed(&repo, "HEAD", "company/theirs");
    let tree = rig.at("tree");
    worktree(&repo, &tree, "fix");
    let upstream = "[branch \"fix\"]\n remote = company\n merge = refs/heads/theirs\n";
    add_settings(&repo, upstream);
    let news = ["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "x"];
    let news = run(&repo, &news);
    run(&repo, &["update-ref", "refs/heads/theirs", &news]);
    TwoRemotes {
        rig,
        of_origin: repo,
        of_company: tree,
    }
}

impl TwoRemotes {
    async fn problem_and_behind(&self, folder: &Path) -> (Value, Value) {
        let seen = self.rig.changes(folder).await;
        (seen["fetchProblem"].clone(), seen["behind"].clone())
    }

    async fn assert_only_origin_has(&self, problem: Option<String>) {
        assert!(problem.is_some());
        assert_eq!(self.rig.fetch(&self.of_company).await, None);
        let company = self.problem_and_behind(&self.of_company).await;
        assert_eq!(company, (Value::Null, json!(1)));
        let origin = self.problem_and_behind(&self.of_origin).await;
        assert_eq!(origin.0, json!(problem));
    }
}

#[tokio::test]
async fn only_the_remote_of_the_branch_is_fetched() {
    let two = two_remotes_and_news_of_company();
    assert_eq!(two.rig.fetch(&two.of_origin).await, None);
    let before = two.problem_and_behind(&two.of_company).await;
    assert_eq!(before, (Value::Null, json!(0)));
    assert_eq!(two.rig.fetch(&two.of_company).await, None);
    let after = two.problem_and_behind(&two.of_company).await;
    assert_eq!(after, (Value::Null, json!(1)));
}

#[tokio::test]
async fn a_remote_that_fails_holds_up_no_other() {
    let two = two_remotes_and_news_of_company();
    let set_url = ["remote", "set-url", "origin", "no-such-repo"];
    run(&two.of_origin, &set_url);
    let failed = two.rig.fetch(&two.of_origin).await;
    two.assert_only_origin_has(failed).await;
}

#[tokio::test]
async fn a_remote_that_is_slow_holds_up_no_other() {
    let two = two_remotes_and_news_of_company();
    let slow = slow_fetch(&two.rig, &two.of_origin, "origin").await;
    assert_eq!(two.rig.fetch(&two.of_origin).await, slow);
    two.assert_only_origin_has(slow).await;
}

async fn slow_fetch(rig: &Rig, repo: &Path, remote: &str) -> Option<String> {
    let stuck = CliScript {
        stay_after_eof: true,
        ..CliScript::default()
    };
    let mut git = rig.reader(repo).await;
    git.git = write_recording_cli(&rig.at(""), "stuck", &stuck).unwrap();
    let limit = Duration::from_millis(300);
    let impatient = FoldersState {
        limits: Limits {
            fetch: limit,
            ..rig.state.limits
        },
        ..rig.state.clone()
    };
    let place = rig.folders.place_of(repo).await.unwrap();
    let key = fetch::key_of(&place.repo, remote);
    let fetched = impatient.fetch_unless_recent(&git, remote, &key).await;
    assert_eq!(fetched, Fetched::TooSlow(limit));
    fetched.problem()
}
