use super::*;
use crate::act::{Action, Outcome, Seen};

fn how(method: Method, delete_branch: bool) -> MergeHow {
    MergeHow {
        method,
        delete_branch,
    }
}

fn done(branch_problem: Option<&str>) -> Result<Merged, HostError> {
    let branch_problem = branch_problem.map(str::to_string);
    Ok(Merged { branch_problem })
}

async fn read_once(change: impl FnOnce(&Fake)) -> (Fake, HostCtx, Pull) {
    let fake = Fake::asking_me(&[pull(1)]);
    change(&fake);
    let at = ctx(&fake);
    let pull = HOST.one_to_show(&at, &id(1)).await.unwrap().unwrap();
    (fake, at, pull)
}

type Change<'a> = &'a dyn Fn(&Fake);

const MERGE: &str = "Merge";
const APPROVE: &str = "Approve";

async fn act(at: &HostCtx, pull: &Pull, operation: &str) -> Result<(), HostError> {
    match operation {
        MERGE => GitHub
            .merge(at, pull, how(Method::Squash, true))
            .await
            .map(|_| ()),
        _ => GitHub.approve(at, pull).await,
    }
}

#[tokio::test]
async fn merges() {
    for (method, name) in [
        (Method::Squash, "SQUASH"),
        (Method::Merge, "MERGE"),
        (Method::Rebase, "REBASE"),
    ] {
        let (fake, at, pull) = read_once(|_| {}).await;
        assert_eq!(
            GitHub.merge(&at, &pull, how(method, false)).await,
            done(None)
        );
        let input =
            json!({ "pullRequestId": "PR_1", "expectedHeadOid": HEAD, "mergeMethod": name });
        assert_eq!(fake.variables_of(MERGE), [json!({ "input": input })]);
        assert_eq!(GitHub.one(&at, &id(1)).await, Ok(None));
    }

    let no = || Err(HostError::Refused("Not this way.".to_string()));
    for operation in [MERGE, APPROVE] {
        let (fake, at, pull) = read_once(|_| {}).await;
        fake.instead(operation, refused("Not this way."));
        assert_eq!(act(&at, &pull, operation).await, no());

        fake.world().pushed_before_changes = true;
        assert_eq!(act(&at, &pull, operation).await, Err(HostError::NewCommits));

        for lost in [CallError::Unknown, refusal(502, "Bad Gateway")] {
            fake.instead(operation, Err(lost));
            assert_eq!(act(&at, &pull, operation).await, Err(HostError::Unknown));
        }
        fake.instead(operation, Ok(json!({ "data": null })));
        assert_eq!(act(&at, &pull, operation).await, Err(HostError::Unknown));
        let limited = json!({ "errors": [error("RATE_LIMITED", "Too many")] });
        fake.instead(operation, Ok(limited));
        assert_eq!(act(&at, &pull, operation).await, Err(HostError::TooMany));

        let (fake, at, pull) = read_once(|_| {}).await;
        fake.world().pushed_before_changes = true;
        fake.world().is_silent_after_changes = true;
        fake.instead(operation, refused("Not this way."));
        assert_eq!(act(&at, &pull, operation).await, no());
    }
}

#[tokio::test]
async fn merged_although_it_said_no() {
    for operation in [MERGE, APPROVE] {
        let (fake, at, pull) = read_once(|_| {}).await;
        fake.instead(operation, refused("Something went wrong."));
        fake.world().state_after_changes = Some("MERGED");
        assert_eq!(act(&at, &pull, operation).await, Err(HostError::Unknown));
    }

    let fake = Fake::asking_me(&[pull(1)]);
    let rig = fake.rig();
    rig.update().await;
    fake.instead(MERGE, refused("Something went wrong."));
    fake.world().state_after_changes = Some("MERGED");
    let seen = Seen {
        head: Some(HEAD.to_string()),
        updated_at: 0,
    };
    let merge = Action::Merge(how(Method::Squash, false));
    let key = "github:acme/web-app:1";
    let outcome = rig.pulls.act(key, seen, merge).await;
    assert_eq!(outcome, Outcome::Done(Merged::default()));
    assert!(rig.keys().is_empty());
}

#[tokio::test]
async fn closed_by_someone_else() {
    for operation in [MERGE, APPROVE] {
        let (fake, at, pull) = read_once(|_| {}).await;
        fake.instead(operation, refused("It is closed."));
        fake.world().state_after_changes = Some("CLOSED");
        assert_eq!(act(&at, &pull, operation).await, Err(HostError::Gone));
    }
}

#[tokio::test]
async fn the_branch() {
    let squash = |delete| how(Method::Squash, delete);
    let (fake, at, pull) = read_once(|_| {}).await;
    assert_eq!(GitHub.merge(&at, &pull, squash(true)).await, done(None));
    let input = json!({ "input": { "refId": "REF" } });
    assert_eq!(fake.variables_of("DeleteBranch"), [input]);
    let uses = json!({
        "owner": "acme", "repo": "web-app", "branch": "change-1", "ref": "refs/heads/change-1",
    });
    assert_eq!(fake.variables_of("UsesOfBranch"), [uses]);

    let nothing = |_: &Fake| {};
    let fork = |fake: &Fake| {
        let mut world = fake.world();
        world.change(1, "isCrossRepository", json!(true));
    };
    let already_gone = |fake: &Fake| fake.world().has_no_branch = true;
    let others = |fake: &Fake| fake.world().pulls_into_branch = 1;
    let twins = |fake: &Fake| fake.world().pulls_from_branch = vec!["PR_1", "PR_2"];
    let not_told = |fake: &Fake| fake.instead("UsesOfBranch", refused("No."));
    let silent = |fake: &Fake| fake.instead("UsesOfBranch", Err(CallError::Unknown));
    let others_problem = Some("Other open pull requests merge into it.");
    let twins_problem = Some("Other open pull requests come from it.");
    let not_checked = Some("Could not check whether other pull requests merge into it.");
    let cases: [(Change, bool, Option<&str>); 7] = [
        (&nothing, false, None),
        (&fork, true, None),
        (&already_gone, true, None),
        (&others, true, others_problem),
        (&twins, true, twins_problem),
        (&not_told, true, not_checked),
        (&silent, true, not_checked),
    ];
    for (change, delete, problem) in cases {
        let (fake, at, pull) = read_once(change).await;
        let merged = GitHub.merge(&at, &pull, squash(delete)).await;
        assert_eq!(merged, done(problem));
        assert!(fake.variables_of("DeleteBranch").is_empty());
    }

    for (is_gone_by_then, problem) in [(false, Some("It is protected.")), (true, None)] {
        let (fake, at, pull) = read_once(|_| {}).await;
        fake.world().pulls_from_branch = vec!["PR_1"];
        fake.instead("DeleteBranch", refused("It is protected."));
        if is_gone_by_then {
            let gone = json!({ "data": { "repository": { "ref": null } } });
            fake.instead("Branch", Ok(gone));
        }
        let merged = GitHub.merge(&at, &pull, squash(true)).await;
        assert_eq!(merged, done(problem));
        let place = json!({ "owner": "acme", "repo": "web-app", "ref": "refs/heads/change-1" });
        assert_eq!(fake.variables_of("Branch"), [place]);
    }
}

#[tokio::test]
async fn approves() {
    let (fake, at, pull) = read_once(|_| {}).await;
    assert_eq!(GitHub.approve(&at, &pull).await, Ok(()));
    let input = json!({ "pullRequestId": "PR_1", "commitOID": HEAD, "event": "APPROVE" });
    assert_eq!(fake.variables_of(APPROVE), [json!({ "input": input })]);
    let now = GitHub.one(&at, &id(1)).await.unwrap().unwrap();
    assert!(now.has_my_approval() && !now.can_approve);

    let own = "Can not approve your own pull request";
    fake.instead(APPROVE, refused(own));
    let refused = Err(HostError::Refused(own.to_string()));
    assert_eq!(GitHub.approve(&at, &pull).await, refused);

    for operation in [MERGE, APPROVE] {
        let (fake, at, pull) = read_once(|_| {}).await;
        fake.world().pulls.clear();
        assert_eq!(act(&at, &pull, operation).await, Err(HostError::Gone));
        assert!(fake.variables_of(operation).is_empty());
    }
}
