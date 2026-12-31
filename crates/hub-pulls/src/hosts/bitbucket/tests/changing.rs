use super::*;
use crate::act::{Action, Outcome, Seen};
use crate::hosts::bitbucket::fake::{APPROVE, BRANCH, MERGE};
use crate::testing::Asked;

const SQUASH: Action = Action::Merge(MergeHow {
    method: Method::Squash,
    delete_branch: false,
});

const DELETING: Action = Action::Merge(MergeHow {
    method: Method::Squash,
    delete_branch: true,
});

fn done() -> Outcome {
    Outcome::Done(Merged::default())
}

fn seen_in(list: &Value) -> Seen {
    let pull = &list["pulls"][0];
    Seen {
        head: pull["head"].as_str().map(str::to_string),
        updated_at: pull["updatedAt"].as_i64().unwrap(),
    }
}

async fn read_once() -> (Fake, Rig, Seen) {
    let (fake, rig) = one_pull();
    let seen = seen_in(&rig.update().await);
    (fake, rig, seen)
}

fn changes(fake: &Fake) -> Vec<Asked> {
    [MERGE, APPROVE]
        .iter()
        .flat_map(|tool| fake.asked(tool))
        .collect()
}

fn push(fake: &Fake) {
    let mut world = fake.world();
    world.heads.insert(1, json!("77c1aa3b9d2e"));
    world.to_review[0]["updated_on"] = json!("2026-12-30T12:00:00+00:00");
}

#[tokio::test]
async fn merges() {
    let (fake, rig, seen) = read_once().await;
    let (events, asked) = (rig.bus.seq(), fake.calls.asked().len());
    let again = fake.calls.hold_all(TO_REVIEW);
    let merging = rig.pulls.act(KEY, seen, SQUASH);
    let release = async {
        until("the newest state", || fake.asked(TO_REVIEW).len() == 2).await;
        assert!(changes(&fake).is_empty());
        again.release();
    };
    let (outcome, ()) = tokio::join!(merging, release);
    assert_eq!(outcome, done());
    assert!(rig.keys().is_empty());
    assert_eq!(rig.bus.seq(), events + 1);
    let asked: Vec<Asked> = fake.calls.asked().split_off(asked);
    let place = |what: &str| {
        asked
            .iter()
            .position(|asked| asked.what.contains(what))
            .unwrap()
    };
    assert!(place(HEAD) < place(MERGE));
    assert_eq!(
        asked[place(MERGE)].args,
        json!({
            "workspaceId": "acme", "repoId": "web-app", "prId": 1, "mergeStrategy": "squash",
            "closeSourceBranch": false,
        })
    );
}

#[tokio::test]
async fn what_is_asked() {
    for (method, strategy) in [
        (Method::Squash, "squash"),
        (Method::Merge, "merge_commit"),
        (Method::Rebase, "rebase_fast_forward"),
    ] {
        let (fake, rig, seen) = read_once().await;
        let how = MergeHow {
            method,
            delete_branch: true,
        };
        assert_eq!(rig.pulls.act(KEY, seen, Action::Merge(how)).await, done());
        let args = &fake.asked(MERGE)[0].args;
        assert_eq!(args["mergeStrategy"], strategy);
        assert_eq!(args["closeSourceBranch"], true);
    }
}

#[tokio::test]
async fn not_what_was_seen() {
    for action in [SQUASH, Action::Approve] {
        let (fake, rig, seen) = read_once().await;
        push(&fake);
        let outcome = rig.pulls.act(KEY, seen.clone(), action).await;
        assert!(matches!(outcome, Outcome::NewCommits(_)), "{outcome:?}");
        assert_eq!(rig.list()["pulls"][0]["head"], "77c1aa3b9d2e");
        assert_eq!(rig.bus.seq(), 2);

        let without_head = Seen { head: None, ..seen };
        let outcome = rig.pulls.act(KEY, without_head.clone(), action).await;
        assert!(matches!(outcome, Outcome::NewCommits(_)), "{outcome:?}");

        fake.world().closed.insert(1);
        assert_eq!(
            rig.pulls.act(KEY, without_head.clone(), action).await,
            Outcome::Gone
        );
        assert!(rig.keys().is_empty());
        assert_eq!(
            rig.pulls.act(KEY, without_head, action).await,
            Outcome::Gone
        );
        assert!(changes(&fake).is_empty());
    }
}

#[tokio::test]
async fn the_host_says_no() {
    for (action, tool) in [(SQUASH, MERGE), (Action::Approve, APPROVE)] {
        let (fake, rig, seen) = read_once().await;
        let before = rig.list();
        fake.instead(tool, Err(refusal(400, "Two approvals are missing.")));
        let refused = Outcome::Refused("Two approvals are missing.".to_string());
        assert_eq!(rig.pulls.act(KEY, seen.clone(), action).await, refused);
        assert_eq!(rig.list(), before);

        let sent = changes(&fake).len();
        let unreachable = "The connection failed.".to_string();
        for what in [ONE_PULL, TO_REVIEW] {
            fake.instead(what, Err(CallError::Unreachable(unreachable.clone())));
            assert_eq!(
                rig.pulls.act(KEY, seen.clone(), action).await,
                Outcome::Unreachable("Bitbucket", unreachable.clone())
            );
            fake.as_usual(what);
        }
        assert_eq!(changes(&fake).len(), sent);
        assert_eq!(rig.list(), before);
    }
}

#[tokio::test(start_paused = true)]
async fn nobody_knows() {
    for lost in [
        CallError::Unknown,
        refusal(503, "Oops"),
        refusal(408, "Slow"),
    ] {
        for (action, tool) in [(SQUASH, MERGE), (Action::Approve, APPROVE)] {
            let (fake, rig, seen) = read_once().await;
            fake.world().once_done.insert(tool, Err(lost.clone()));
            assert_eq!(rig.pulls.act(KEY, seen, action).await, done(), "{lost:?}");
            assert_eq!(changes(&fake).len(), 1);

            let (fake, rig, seen) = read_once().await;
            let looks = fake.asked(ONE_PULL).len();
            fake.instead(tool, Err(lost.clone()));
            let outcome = rig.pulls.act(KEY, seen, action).await;
            assert_eq!(outcome, Outcome::NotKnown, "{lost:?}");
            assert_eq!(changes(&fake).len(), 1);
            assert_eq!(fake.asked(ONE_PULL).len(), looks + 4);
            assert_eq!(rig.keys(), [KEY]);
        }
    }
}

#[tokio::test]
async fn the_newest_commit_is_read_again() {
    for (action, tool) in [(SQUASH, MERGE), (Action::Approve, APPROVE)] {
        for failure in [
            refusal(500, "Oops"),
            refusal(404, "Not Found"),
            refusal(429, "Slow down"),
            CallError::Unknown,
        ] {
            let (fake, rig, seen) = read_once().await;
            fake.instead(HEAD, Err(failure.clone()));
            let outcome = rig.pulls.act(KEY, seen, action).await;
            assert!(
                matches!(outcome, Outcome::Unreachable("Bitbucket", _)),
                "{failure:?}: {outcome:?}"
            );
            assert!(changes(&fake).is_empty(), "{failure:?}");
        }
        for status in [401, 403] {
            let (fake, rig, seen) = read_once().await;
            fake.instead(HEAD, Err(refusal(status, "No")));
            assert_eq!(rig.pulls.act(KEY, seen, action).await, done());
            assert_eq!(fake.asked(tool).len(), 1);

            let (fake, rig, seen) = read_once().await;
            fake.instead(HEAD, Err(refusal(status, "No")));
            push(&fake);
            let outcome = rig.pulls.act(KEY, seen, action).await;
            assert!(matches!(outcome, Outcome::NewCommits(_)), "{outcome:?}");
            assert!(changes(&fake).is_empty());
        }

        let (fake, rig) = one_pull();
        fake.instead(HEAD, Ok(json!({ "source": null })));
        let seen = seen_in(&rig.update().await);
        assert_eq!(seen.head, None);
        assert_eq!(rig.pulls.act(KEY, seen, action).await, done());
        assert_eq!(fake.asked(tool).len(), 1);
    }
}

#[tokio::test]
async fn one_at_a_time() {
    let fake = Fake::with(&[row("acme/web-app", 1), row("acme/web-app", 2)]);
    let rig = fake.rig();
    let list = rig.update().await;
    let seen = |number: usize| Seen {
        head: Some("5842fd26aaaa".to_string()),
        updated_at: list["pulls"][2 - number]["updatedAt"].as_i64().unwrap(),
    };
    let held = fake.calls.hold_all(MERGE);
    let other = "bitbucket:acme/web-app:2";
    let second = async {
        until("both to be sent", || fake.asked(MERGE).len() == 2).await;
        for action in [SQUASH, Action::Approve] {
            assert_eq!(rig.pulls.act(KEY, seen(1), action).await, Outcome::Busy);
        }
        held.release();
    };
    let (one, two, ()) = tokio::join!(
        rig.pulls.act(KEY, seen(1), SQUASH),
        rig.pulls.act(other, seen(2), SQUASH),
        second
    );
    assert_eq!((one, two), (done(), done()));
    assert_eq!(changes(&fake).len(), 2);
    assert_eq!(rig.pulls.act(KEY, seen(1), SQUASH).await, Outcome::Gone);
}

#[tokio::test]
async fn leaving_does_not_stop_it() {
    let (fake, rig, seen) = read_once().await;
    let held = fake.calls.hold_all(MERGE);
    let pulls = rig.pulls.clone();
    let page = tokio::spawn(async move { pulls.act(KEY, seen, SQUASH).await });
    until("the merge to be sent", || fake.asked(MERGE).len() == 1).await;
    page.abort();
    assert!(page.await.unwrap_err().is_cancelled());
    held.release();
    until("the pull request to go", || rig.keys().is_empty()).await;
    assert_eq!(changes(&fake).len(), 1);
}

#[tokio::test]
async fn the_branch() {
    let kept = Outcome::Done(Merged {
        branch_problem: Some("Bitbucket kept it.".to_string()),
    });
    for (action, keeps, instead, outcome, asked) in [
        (DELETING, true, None, kept, 1),
        (DELETING, false, None, done(), 1),
        (DELETING, true, Some(CallError::Unknown), done(), 1),
        (SQUASH, true, None, done(), 0),
    ] {
        let (fake, rig, seen) = read_once().await;
        fake.world().keeps_branches = keeps;
        if let Some(failure) = instead {
            fake.instead(BRANCH, Err(failure));
        }
        assert_eq!(rig.pulls.act(KEY, seen, action).await, outcome);
        let lookups = fake.asked(BRANCH);
        assert_eq!(lookups.len(), asked);
        for lookup in lookups {
            let args = json!({
                "workspaceId": "acme", "repoId": "web-app", "branchName": "change-1",
            });
            assert_eq!(lookup.args, args);
        }
    }
}

#[tokio::test]
async fn merged_or_not() {
    let how = MergeHow {
        method: Method::Squash,
        delete_branch: true,
    };
    let empty = json!({ "content": [], "isError": false });
    let no_json = json!({ "content": [{ "type": "text", "text": "Merged!" }] });
    for accepted in [empty, no_json, answer_with(json!({ "state": "MERGED" }))] {
        for (after, outcome) in [
            (
                Some(Ok(answer_with(json!({ "state": "MERGED" })))),
                Ok(Merged::default()),
            ),
            (
                Some(Ok(answer_with(json!({ "state": "OPEN" })))),
                Err(HostError::Unknown),
            ),
            (Some(Err(CallError::Unknown)), Ok(Merged::default())),
            (Some(Ok(answer_with(json!({})))), Ok(Merged::default())),
            (None, Ok(Merged::default())),
        ] {
            let (fake, _) = one_pull();
            let at = ctx(&fake);
            let pull = Bitbucket.one(&at, &id(1)).await.unwrap().unwrap();
            fake.world().once_done.insert(MERGE, Ok(accepted.clone()));
            if let Some(after) = after {
                fake.instead(ONE_PULL, after);
            }
            assert_eq!(Bitbucket.merge(&at, &pull, how).await, outcome);
            assert_eq!(fake.asked(MERGE).len(), 1);
        }
    }
}

#[tokio::test]
async fn approves() {
    let (fake, rig, seen) = read_once().await;
    fake.world()
        .checks
        .insert(1, json!([blocking("resolved_tasks")]));
    assert_eq!(rig.pulls.act(KEY, seen, Action::Approve).await, done());
    let args = json!({ "workspaceId": "acme", "repoId": "web-app", "prId": 1 });
    assert_eq!(fake.asked(APPROVE)[0].args, args);
    let pull = rig.list()["pulls"][0].take();
    assert_eq!(pull["canApprove"], false);
    assert_eq!(
        pull["people"],
        json!([{ "name": "Me", "status": "approved", "me": true }])
    );
    until("the pull request to be read again", || {
        rig.list()["pulls"][0]["merge"] == "no"
    })
    .await;
    assert_eq!(rig.list()["pulls"][0]["canApprove"], false);
}

#[tokio::test]
async fn a_paused_host_is_not_looked_at_again() {
    let (fake, rig, seen) = read_once().await;
    fake.instead(BRANCH, Err(refusal(429, "Slow down")));
    assert_eq!(rig.pulls.act(KEY, seen, DELETING).await, done());
    let asked = fake.calls.asked();
    assert_eq!(asked.last().unwrap().what, BRANCH);
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fake.calls.asked(), asked);
    let told = "It was asked too often. The Hub tries again in 5 minutes.";
    assert_eq!(problem(&rig.list()), told);
}
