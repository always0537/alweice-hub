mod changing;

use std::sync::Arc;

use hub_base::clock::ManualClock;
use hub_base::testing::START;
use tokio::time::Instant;

use super::fake::{Fake, HEAD, asked_person, asked_team, error, pull, refused, review};
use super::*;
use crate::calls::CallError;
use crate::ctx::Memo;
use crate::pull::{Build, Merge, Method, PersonStatus, Reason};
use crate::rig::keys;
use crate::testing::refusal;

const HOST: &dyn GitHost = &GitHub;

fn id(number: u64) -> PullId {
    PullId {
        full_name: "acme/web-app".to_string(),
        number,
    }
}

fn place(number: u64) -> Value {
    json!({ "owner": "acme", "repo": "web-app", "number": number })
}

fn ctx(fake: &Fake) -> HostCtx {
    let clock = Arc::new(ManualClock::new(START));
    let calls = Arc::new(fake.calls.clone());
    HostCtx::new("github", calls, clock, Memo::default(), false)
}

async fn listed(fake: &Fake) -> Vec<Pull> {
    HOST.list_to_show(&ctx(fake), &[]).await.unwrap()
}

async fn listed_with(changes: &[(&str, Value)]) -> Pull {
    let mut one = pull(1);
    for (field, value) in changes {
        one[*field] = value.clone();
    }
    listed(&Fake::asking_me(&[one])).await.remove(0)
}

fn nodes(nodes: &[Value]) -> Value {
    json!({ "nodes": nodes })
}

#[tokio::test]
async fn the_list() {
    let fake = Fake::asking_me(&[1, 2, 3, 4].map(pull));
    {
        let mut world = fake.world();
        world.mine = vec![1];
        world.asked = vec![2, 3];
        world.reviewed = vec![1, 3, 4];
        world.change(3, "reviewRequests", nodes(&[asked_team("Core")]));
        world.change(4, "latestReviews", nodes(&[review("me", "COMMENTED")]));
        let commit = json!({ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } });
        world.change(2, "commits", nodes(&[commit]));
    }
    let list = fake.rig().update().await;
    assert_eq!(list["hosts"][0]["problem"], Value::Null);
    let key = |number| format!("github:acme/web-app:{number}");
    assert_eq!(keys(&list), [4, 3, 2, 1].map(key));
    assert_eq!(
        list["pulls"][2],
        json!({
            "key": key(2), "host": "github", "repo": "web-app", "number": 2,
            "title": "Change 2", "author": "ann",
            "url": "https://github.com/acme/web-app/pull/2",
            "updatedAt": 1_798_624_802, "mine": false, "head": HEAD, "merge": "yes",
            "reasons": [], "said": null, "build": "passed", "canApprove": true,
            "methods": ["squash", "merge", "rebase"], "canDeleteBranch": true, "target": "main",
            "people": [{ "name": "me", "status": "waiting", "me": true }],
        })
    );
    let role = |pull: &Value| json!([pull["number"], pull["mine"], pull["canApprove"]]);
    let roles: Vec<Value> = list["pulls"].as_array().unwrap().iter().map(role).collect();
    let reviewer = |number| json!([number, false, true]);
    assert_eq!(
        roles,
        [
            reviewer(4),
            reviewer(3),
            reviewer(2),
            json!([1, true, false])
        ]
    );
    assert_eq!(
        fake.variables_of("List"),
        [json!({
            "mine": "is:pr is:open author:@me",
            "asked": "is:pr is:open review-requested:@me",
            "reviewed": "is:pr is:open reviewed-by:@me",
            "mineIsRead": false, "askedIsRead": false, "reviewedIsRead": false,
        })]
    );
    assert_eq!(fake.operations(), ["List"]);
}

#[tokio::test]
async fn the_list_has_pages() {
    let pulls = |count: u64| (1..=count).map(pull).collect::<Vec<_>>();
    let fake = Fake::asking_me(&pulls(10));
    (fake.world().mine, fake.world().reviewed) = ((1..=10).collect(), (1..=10).collect());
    assert_eq!(listed(&fake).await.len(), 10);
    assert_eq!(fake.operations(), ["List"]);

    let fake = Fake::asking_me(&pulls(40));
    (fake.world().mine, fake.world().reviewed) = (vec![40], (1..=10).collect());
    let list = listed(&fake).await;
    assert_eq!(list.len(), 40);
    let mine: Vec<_> = list.iter().filter(|pull| pull.mine).collect();
    assert_eq!((mine.len(), mine[0].number), (1, 40));
    assert!(!mine[0].can_approve);
    let asked = fake.variables_of("List");
    assert_eq!(asked.len(), 4);
    for (asked, after) in asked[1..].iter().zip(["10", "20", "30"]) {
        assert_eq!(asked["askedAfter"], after);
        assert_eq!(asked["mineIsRead"], true);
        assert_eq!(asked["reviewedIsRead"], true);
        assert_eq!(asked["askedIsRead"], false);
    }

    let fake = Fake::asking_me(&pulls(71));
    assert_eq!(listed(&fake).await.len(), 70);
    assert_eq!(fake.operations().len(), 7);

    let half = json!({ "viewer": { "login": "me" }, "asked": null });
    let half = json!({ "data": half, "errors": [error("FORBIDDEN", "No.")] });
    for failure in [Err(CallError::Unknown), refused("No."), Ok(half)] {
        let fake = Fake::asking_me(&pulls(40));
        let rig = fake.rig();
        let before = rig.update().await["pulls"].take();
        fake.world().fails_after = Some(("10", failure));
        let list = rig.update().await;
        assert_ne!(list["hosts"][0]["problem"], Value::Null);
        assert_eq!(list["pulls"], before);
    }
}

#[tokio::test(start_paused = true)]
async fn the_search_may_be_behind() {
    let fake = Fake::asking_me(&[1, 2].map(pull));
    fake.world().search_is_behind = true;
    fake.world().change(1, "state", json!("MERGED"));
    fake.world().change(1, "mergeable", json!("UNKNOWN"));
    let list = listed(&fake).await;
    assert_eq!((list.len(), list[0].number), (1, 2));
    assert_eq!(fake.operations(), ["List"]);
}

#[tokio::test]
async fn the_people() {
    let opinions = [
        review("bo", "APPROVED"),
        review("cy", "CHANGES_REQUESTED"),
        review("di", "DISMISSED"),
        review("passer-by", "APPROVED"),
        review("me", "APPROVED"),
    ];
    let latest = [
        review("bo", "COMMENTED"),
        review("di", "DISMISSED"),
        review("eve", "COMMENTED"),
        review("ann", "COMMENTED"),
        json!({ "state": "COMMENTED", "author": null }),
    ];
    let hidden_team = json!({ "requestedReviewer": null });
    let asked = [
        asked_person("me"),
        asked_person("cy"),
        asked_team("Core"),
        hidden_team,
    ];
    let pull = listed_with(&[
        ("latestOpinionatedReviews", nodes(&opinions)),
        ("latestReviews", nodes(&latest)),
        ("reviewRequests", nodes(&asked)),
    ])
    .await;
    let people: Vec<_> = pull.people.iter().map(|p| (&*p.name, p.status)).collect();
    let (approved, waiting) = (PersonStatus::Approved, PersonStatus::Waiting);
    assert_eq!(
        people,
        [
            ("cy", PersonStatus::Changes),
            ("bo", approved),
            ("passer-by", approved),
            ("di", waiting),
            ("eve", waiting),
            ("me", waiting),
            ("Core", waiting),
        ]
    );
    assert!(pull.can_approve);
    let me: Vec<_> = pull.people.iter().filter(|person| person.me).collect();
    assert_eq!((me.len(), &*me[0].name), (1, "me"));

    for (field, state, author, can_approve) in [
        ("latestReviews", "COMMENTED", "ann", true),
        ("latestOpinionatedReviews", "APPROVED", "ann", false),
        ("latestReviews", "COMMENTED", "me", false),
    ] {
        let mut one = super::fake::pull(1);
        one["author"]["login"] = json!(author);
        one["reviewRequests"] = nodes(&[]);
        one[field] = nodes(&[review("me", state)]);
        let fake = Fake::asking_me(&[one]);
        if author == "me" {
            fake.world().mine = vec![1];
        }
        let pull = listed(&fake).await.remove(0);
        assert_eq!(pull.can_approve, can_approve, "{author} {state}");
    }
}

fn check_run(is_required: bool, status: &str, conclusion: Value) -> Value {
    json!({ "status": status, "conclusion": conclusion, "isRequired": is_required })
}

fn status(is_required: bool, state: &str) -> Value {
    json!({ "state": state, "isRequired": is_required })
}

#[tokio::test]
async fn why_not() {
    let permission = |permission: &str| {
        let mut repo = pull(1)["repository"].take();
        repo["viewerPermission"] = json!(permission);
        vec![("repository", repo)]
    };
    let state = |state: &str| ("mergeStateStatus", json!(state));
    let blocked = |decision: &str| vec![state("BLOCKED"), ("reviewDecision", json!(decision))];
    let draft = ("isDraft", json!(true));
    let conflicting = ("mergeable", json!("CONFLICTING"));
    for (changes, reason) in [
        (vec![draft.clone()], Reason::Draft),
        (vec![draft, state("BLOCKED")], Reason::Draft),
        (permission("READ"), Reason::NoPermission),
        (permission("TRIAGE"), Reason::NoPermission),
        (vec![conflicting], Reason::Conflicts),
        (vec![state("DIRTY")], Reason::Conflicts),
        (vec![state("BEHIND")], Reason::Behind),
        (blocked("CHANGES_REQUESTED"), Reason::ChangesRequested),
        (blocked("REVIEW_REQUIRED"), Reason::NeedsApproval),
        (blocked("APPROVED"), Reason::Other),
        (vec![state("SOMETHING_NEW")], Reason::Other),
    ] {
        let pull = listed_with(&changes).await;
        let expected = (Merge::No, vec![reason], None);
        assert_eq!((pull.merge, pull.reasons, pull.said), expected);
    }
    for name in ["CLEAN", "HAS_HOOKS", "UNSTABLE"] {
        let pull = listed_with(&[state(name)]).await;
        assert_eq!((pull.merge, pull.reasons), (Merge::Yes, vec![]), "{name}");
    }

    let finished = |is_required, how: &str| check_run(is_required, "COMPLETED", json!(how));
    let running = check_run(true, "IN_PROGRESS", Value::Null);
    for (check, reason) in [
        (finished(true, "FAILURE"), Reason::BuildFailed),
        (finished(true, "TIMED_OUT"), Reason::BuildFailed),
        (status(true, "ERROR"), Reason::BuildFailed),
        (running, Reason::BuildRunning),
        (status(true, "EXPECTED"), Reason::BuildRunning),
        (finished(true, "SKIPPED"), Reason::Other),
        (status(true, "SUCCESS"), Reason::Other),
        (finished(false, "FAILURE"), Reason::Other),
        (status(false, "PENDING"), Reason::Other),
    ] {
        let fake = Fake::asking_me(&[pull(1)]);
        fake.world().change(1, "mergeStateStatus", json!("BLOCKED"));
        fake.world().checks = json!([check]);
        assert_eq!(listed(&fake).await[0].reasons, [reason], "{check}");
    }

    let fake = Fake::asking_me(&[1, 2, 3, 4, 5].map(pull));
    for number in [2, 4] {
        let mut world = fake.world();
        world.change(number, "mergeStateStatus", json!("BLOCKED"));
        world.change(number, "reviewDecision", json!("REVIEW_REQUIRED"));
    }
    fake.world().checks = json!([status(true, "FAILURE")]);
    let blocked = listed(&fake).await.remove(1);
    let both = [Reason::BuildFailed, Reason::NeedsApproval];
    assert_eq!(blocked.reasons, both);
    assert_eq!(fake.variables_of("RequiredChecks"), [2, 4].map(place));
    assert_eq!(fake.operations().len(), 3);

    fake.world().change(2, "reviewDecision", Value::Null);
    for failure in [refused("No."), Err(CallError::Unknown)] {
        fake.instead("RequiredChecks", failure);
        let pulls = listed(&fake).await.into_iter();
        let reasons: Vec<_> = pulls.map(|pull| pull.reasons).collect();
        let (other, approval) = (vec![Reason::Other], vec![Reason::NeedsApproval]);
        assert_eq!(reasons, [vec![], other, vec![], approval, vec![]]);
    }
}

#[tokio::test(start_paused = true)]
async fn not_known_yet() {
    for (later, looks, merge) in [
        (vec!["CLEAN"], 1, Merge::Yes),
        (vec!["UNKNOWN", "BEHIND"], 2, Merge::No),
        (vec!["UNKNOWN", "UNKNOWN"], 2, Merge::Checking),
    ] {
        let fake = Fake::asking_me(&[pull(1), pull(2)]);
        {
            let mut world = fake.world();
            world.change(1, "mergeable", json!("UNKNOWN"));
            world.change(1, "mergeStateStatus", json!("UNKNOWN"));
            world.later_states.insert(1, later);
        }
        let started = Instant::now();
        let pulls = listed(&fake).await;
        assert_eq!((pulls[0].merge, pulls[1].merge), (merge, Merge::Yes));
        assert_eq!(started.elapsed(), Duration::from_secs(3) * looks);
        assert_eq!(fake.variables_of("Again"), vec![place(1); looks as usize]);
    }

    let fake = Fake::asking_me(&[pull(1)]);
    fake.world().change(1, "mergeable", json!("UNKNOWN"));
    fake.instead("Again", Err(CallError::Unknown));
    assert_eq!(listed(&fake).await[0].merge, Merge::Checking);
}

#[tokio::test]
async fn the_build() {
    for (state, build) in [
        (json!("SUCCESS"), Some(Build::Passed)),
        (json!("FAILURE"), Some(Build::Failed)),
        (json!("ERROR"), Some(Build::Failed)),
        (json!("PENDING"), Some(Build::Running)),
        (json!("EXPECTED"), Some(Build::Running)),
        (Value::Null, None),
    ] {
        let commit = json!({ "commit": { "statusCheckRollup": { "state": state } } });
        let pull = listed_with(&[("commits", nodes(&[commit]))]).await;
        assert_eq!(pull.build, build, "{state}");
    }
    assert_eq!(listed_with(&[]).await.build, None);
}

#[tokio::test]
async fn what_a_repo_allows() {
    let (squash, merge, rebase) = (Method::Squash, Method::Merge, Method::Rebase);
    for (allowed, methods) in [
        ([true, true, true], vec![squash, merge, rebase]),
        ([true, false, true], vec![squash, rebase]),
        ([false, true, false], vec![merge]),
        ([false, false, false], vec![]),
    ] {
        let mut repo = pull(1)["repository"].take();
        repo["squashMergeAllowed"] = json!(allowed[0]);
        repo["mergeCommitAllowed"] = json!(allowed[1]);
        repo["rebaseMergeAllowed"] = json!(allowed[2]);
        let pull = listed_with(&[("repository", repo)]).await;
        assert_eq!(pull.methods, methods);
    }
    for is_fork in [true, false] {
        let pull = listed_with(&[("isCrossRepository", json!(is_fork))]).await;
        assert_eq!(pull.can_delete_branch, !is_fork);
    }
}

#[tokio::test]
async fn one_pull() {
    let fake = Fake::asking_me(&[1, 2, 3, 4].map(pull));
    {
        let mut world = fake.world();
        world.asked = vec![1, 2, 3];
        world.change(1, "reviewRequests", nodes(&[asked_team("Core")]));
        world.change(2, "state", json!("MERGED"));
        world.change(3, "state", json!("CLOSED"));
    }
    let at = ctx(&fake);
    let in_list = GitHub.list(&at, &[]).await.unwrap();
    assert_eq!(in_list.len(), 1);
    let alone = GitHub.one(&at, &id(1)).await.unwrap().unwrap();
    assert_eq!(alone, in_list[0]);
    assert!(alone.can_approve);
    assert_eq!(
        fake.variables_of("One"),
        [json!({
            "owner": "acme", "repo": "web-app", "number": 1,
            "mine": "is:pr is:open author:@me repo:acme/web-app",
            "asked": "is:pr is:open review-requested:@me repo:acme/web-app",
            "reviewed": "is:pr is:open reviewed-by:@me repo:acme/web-app",
        })]
    );
    for not_there in [2, 3, 4, 9] {
        assert_eq!(GitHub.one(&at, &id(not_there)).await, Ok(None));
    }

    let mut half = json!({ "viewer": { "login": "me" }, "asked": null });
    half["mine"] = nodes(&[]);
    half["reviewed"] = nodes(&[]);
    half["repository"] = json!({ "pullRequest": pull(1) });
    let half = json!({ "data": half, "errors": [error("FORBIDDEN", "Not this one.")] });
    fake.instead("One", Ok(half));
    let refused = Err(HostError::Refused("Not this one.".to_string()));
    assert_eq!(GitHub.one(&at, &id(1)).await, refused);
}

#[tokio::test]
async fn the_details() {
    let fake = Fake::asking_me(&[pull(1)]);
    let at = ctx(&fake);
    let pull = GitHub.list(&at, &[]).await.unwrap().remove(0);
    let details = Details {
        files: Some(3),
        added: Some(120),
        removed: Some(34),
    };
    assert_eq!(GitHub.details(&at, &pull).await, Ok(details));
    assert_eq!(fake.variables_of("Details"), [place(1)]);
}

#[tokio::test]
async fn what_goes_wrong() {
    let fake = Fake::asking_me(&[pull(1)]);
    let list = async || HOST.list_to_show(&ctx(&fake), &[]).await;
    let because = |said: &str| Err(HostError::Refused(said.to_string()));
    fake.instead("List", refused("Not\u{7} you."));
    assert_eq!(list().await, because("Not you."));
    let undefined = "Field 'x' doesn't exist on type 'User'";
    fake.instead("List", Ok(json!({ "errors": [{ "message": undefined }] })));
    assert_eq!(list().await, because(undefined));
    fake.instead("List", Err(refusal(403, "Slow down.")));
    assert_eq!(list().await, because("Slow down."));
    fake.instead("List", Ok(json!([])));
    assert!(matches!(list().await, Err(HostError::Unreachable(_))));

    let errors = [error("FORBIDDEN", "Not this organization.")];
    let mut data = json!({ "viewer": { "login": "me" }, "mine": null, "reviewed": null });
    data["asked"] = nodes(&[Value::Null, pull(1)]);
    fake.instead("List", Ok(json!({ "data": data, "errors": errors })));
    assert_eq!(list().await.unwrap().len(), 1);
    data["asked"] = Value::Null;
    fake.instead("List", Ok(json!({ "data": data, "errors": errors })));
    assert_eq!(list().await, because("Not this organization."));

    let mut bad = pull(1);
    bad["headRefOid"] = Value::Null;
    data["asked"] = nodes(&[bad]);
    fake.instead("List", Ok(json!({ "data": data })));
    let missing = "the answer has no data.pull.headRefOid".to_string();
    assert_eq!(list().await, Err(HostError::Unreachable(missing)));

    for url in ["http://github.com/acme", "https://evil.example/1"] {
        assert_eq!(listed_with(&[("url", json!(url))]).await.url, None, "{url}");
    }

    for kind in ["RATE_LIMITED", "RATE_LIMIT"] {
        let fake = Fake::asking_me(&[pull(1)]);
        let rig = fake.rig();
        rig.update().await;
        let limited = json!({ "errors": [error(kind, "API rate limit exceeded")] });
        fake.instead("List", Ok(limited));
        let told = "It was asked too often. The Hub tries again in 5 minutes.";
        let list = rig.update().await;
        assert_eq!(list["hosts"][0]["problem"], told);
        assert_eq!(keys(&list).len(), 1);
        fake.as_usual("List");
        rig.clock.advance(5 * 60 - 1);
        assert_eq!(rig.update().await["hosts"][0]["problem"], told);
        assert_eq!(fake.operations().len(), 2);
        rig.clock.advance(1);
        assert_eq!(rig.update().await["hosts"][0]["problem"], Value::Null);
    }
}
