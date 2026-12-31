mod changing;

use std::sync::Arc;

use hub_base::clock::ManualClock;
use hub_base::testing::START;

use super::fake::{CHECKS, Fake, MINE, ONE_PULL, TO_REVIEW, blocking, participant, row};
use super::*;
use crate::ctx::Memo;
use crate::pull::{Build, Merge, Person, PersonStatus, Reason::*};
use crate::rig::{Rig, keys, until};
use crate::testing::{answer_with, refusal};

const HEAD: &str = "?fields=";
const STATUSES: &str = "/statuses";
const SIZE: &str = "/diffstat";
const KEY: &str = "bitbucket:acme/web-app:1";

fn one_pull() -> (Fake, Rig) {
    let fake = Fake::with(&[row("acme/web-app", 1)]);
    let rig = fake.rig();
    (fake, rig)
}

fn id(number: u64) -> PullId {
    PullId {
        full_name: "acme/web-app".to_string(),
        number,
    }
}

fn ctx(fake: &Fake) -> HostCtx {
    let clock = Arc::new(ManualClock::new(START));
    let calls = Arc::new(fake.calls.clone());
    HostCtx::new("bitbucket", calls, clock, Memo::default(), false)
}

fn problem(list: &Value) -> &Value {
    &list["hosts"][0]["problem"]
}

#[tokio::test]
async fn the_list() {
    let fake = Fake::with(&[row("acme/web-app", 1), row("beta/api", 2)]);
    {
        let mut world = fake.world();
        world.workspaces = vec!["acme", "beta"];
        world.to_review[0]["participants"] = json!([
            participant("Me", "me", "REVIEWER", Value::Null),
            participant("review-bot", "bot", "PARTICIPANT", json!("approved")),
            participant("Cy", "cy", "PARTICIPANT", Value::Null),
            participant("Bo", "bo", "REVIEWER", json!("changes_requested")),
        ]);
        world.to_review[0]["reviewers"] = json!([
            { "display_name": "Me", "account_id": "me" },
            { "display_name": "Bo", "account_id": "bo" },
            { "display_name": "Di", "account_id": "di" },
        ]);
        let mut both = row("beta/api", 2);
        both["author"] = json!({ "display_name": "Me", "account_id": "me" });
        world.to_review[1] = both.clone();
        world.mine = vec![both];
        world.statuses = vec!["SUCCESSFUL"];
    }
    let list = fake.rig().update().await;
    assert_eq!(*problem(&list), Value::Null);
    assert_eq!(keys(&list), ["bitbucket:beta/api:2", KEY]);
    assert_eq!(
        list["pulls"][1],
        json!({
            "key": KEY, "host": "bitbucket", "repo": "web-app", "number": 1,
            "title": "Change 1", "author": "Ann",
            "url": "https://bitbucket.org/acme/web-app/pull-requests/1",
            "updatedAt": 1_798_624_801, "mine": false, "head": "5842fd26aaaa", "merge": "yes",
            "reasons": [], "said": null, "build": "passed", "canApprove": true,
            "methods": ["squash", "merge", "rebase"], "canDeleteBranch": true, "target": "master",
            "people": [
                { "name": "Bo", "status": "changes", "me": false },
                { "name": "review-bot", "status": "approved", "me": false },
                { "name": "Me", "status": "waiting", "me": true },
                { "name": "Di", "status": "waiting", "me": false },
            ],
        })
    );
    let mine = &list["pulls"][0];
    assert_eq!(
        (&mine["mine"], &mine["canApprove"]),
        (&json!(true), &json!(false))
    );
    let args = json!({ "workspaceId": "acme", "pagelen": 50 });
    assert_eq!(fake.asked(TO_REVIEW)[0].args, args);
}

#[tokio::test]
async fn at_most_three_pages_of_each_list() {
    let rows: Vec<Value> = (1..=8).map(|number| row("acme/web-app", number)).collect();
    let fake = Fake::with(&rows);
    fake.world().page_size = Some(2);
    let list = fake.rig().update().await;
    assert_eq!(keys(&list).len(), 6);
    let pages = |tool| -> Vec<Value> {
        let asked = fake.asked(tool).into_iter();
        asked.map(|asked| asked.args["page"].clone()).collect()
    };
    assert_eq!(pages(TO_REVIEW), [json!(null), json!(2), json!(3)]);
    assert_eq!(pages(MINE), [json!(null)]);
}

#[tokio::test]
async fn as_many_as_the_host_gives_at_once() {
    let rows: Vec<Value> = (1..=51).map(|number| row("acme/web-app", number)).collect();
    let fake = Fake::with(&rows);
    let list = fake.rig().update().await;
    assert_eq!((problem(&list), keys(&list).len()), (&Value::Null, 51));
    assert_eq!(fake.asked(TO_REVIEW).len(), 2);
}

#[tokio::test]
async fn at_most_four_at_once() {
    let rows: Vec<Value> = (1..=6).map(|number| row("acme/web-app", number)).collect();
    let fake = Fake::with(&rows);
    let rig = fake.rig();
    let held = fake.calls.hold_all(CHECKS);
    rig.pulls.refresh(0);
    until("four at once", || fake.asked(STATUSES).len() == 4).await;
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fake.asked(CHECKS).len(), 4);
    held.release();
    rig.updated().await;
    assert_eq!(fake.asked(CHECKS).len(), 6);
}

#[tokio::test]
async fn who_may_approve() {
    let approved = participant("Me", "me", "REVIEWER", json!("approved"));
    let fake = Fake::with(&[row("acme/web-app", 1), row("acme/web-app", 2)]);
    {
        let mut world = fake.world();
        world.to_review[1]["participants"] = json!([approved]);
        let mut unasked = row("acme/web-app", 3);
        unasked["reviewers"] = json!([]);
        unasked["author"] = json!({ "display_name": "Me" });
        world.mine = vec![unasked];
    }
    let list = fake.rig().update().await;
    let may = list["pulls"].as_array().unwrap().iter();
    let may: Vec<_> = may
        .map(|p| (&p["number"], &p["mine"], &p["canApprove"]))
        .collect();
    let [yes, no] = [&json!(true), &json!(false)];
    assert_eq!(
        may,
        [
            (&json!(3), yes, no),
            (&json!(2), no, no),
            (&json!(1), no, yes)
        ]
    );
}

fn person(status: PersonStatus) -> Person {
    Person {
        name: "Bo".to_string(),
        status,
        me: false,
    }
}

#[test]
fn why_not() {
    let of = |checks: &[Value], status, build| {
        let verdict = Verdict::of(checks, &[person(status)], build);
        (verdict.merge, verdict.reasons, verdict.said)
    };
    let (changes, waiting) = (PersonStatus::Changes, PersonStatus::Waiting);
    let draft = json!({ "type": "pullrequest_state_check", "blocking": true, "state": "DRAFT" });
    let permission = json!({ "type": "current_user_permission_check", "blocking": true });
    let conflicts =
        json!({ "type": "git_mergeability_check", "blocking": true, "reason": "conflicts" });
    for (check, status, build, reasons) in [
        (draft, waiting, None, vec![Draft]),
        (permission, waiting, None, vec![NoPermission]),
        (conflicts.clone(), waiting, None, vec![Conflicts]),
        (
            blocking("minimum_approvals"),
            waiting,
            None,
            vec![NeedsApproval],
        ),
        (
            blocking("minimum_approvals"),
            changes,
            None,
            vec![ChangesRequested, NeedsApproval],
        ),
        (
            blocking("no_changes_requested"),
            changes,
            None,
            vec![ChangesRequested],
        ),
        (
            blocking("failed_builds"),
            waiting,
            Some(Build::Failed),
            vec![BuildFailed],
        ),
        (
            blocking("minimum_successful_builds"),
            waiting,
            Some(Build::Running),
            vec![BuildRunning],
        ),
        (
            blocking("in_progress_builds"),
            waiting,
            None,
            vec![BuildRunning],
        ),
        (blocking("resolved_tasks"), waiting, None, vec![OpenTasks]),
        (
            blocking("maximum_commits_behind"),
            waiting,
            None,
            vec![Behind],
        ),
    ] {
        let expected = (Merge::No, reasons, None);
        assert_eq!(
            of(std::slice::from_ref(&check), status, build),
            expected,
            "{check}"
        );
    }

    let other = |said: &str| (Merge::No, vec![Other], Some(said.to_string()));
    for kind in ["failed_builds", "minimum_successful_builds"] {
        assert_eq!(
            of(&[blocking(kind)], waiting, None),
            other("Needs a passing build")
        );
    }
    assert_eq!(
        of(&[blocking("new_rule")], waiting, None),
        other("new_rule")
    );
    let mut named = blocking("new_rule");
    named["check"]["name"] = json!("Sign the CLA");
    assert_eq!(of(&[named], waiting, None), other("Sign the CLA"));
    let merged = json!({ "type": "pullrequest_state_check", "blocking": true, "state": "MERGED" });
    assert_eq!(
        of(&[merged], waiting, None),
        other("pullrequest_state_check")
    );

    let mut passed = blocking("minimum_approvals");
    passed["blocking"] = json!(false);
    for checks in [vec![], vec![passed]] {
        assert_eq!(of(&checks, waiting, None), (Merge::Yes, vec![], None));
    }
}

#[tokio::test]
async fn several_reasons_come_in_order() {
    let (fake, rig) = one_pull();
    let checks = [
        "maximum_commits_behind",
        "new_rule",
        "in_progress_builds",
        "minimum_successful_builds",
        "minimum_approvals",
    ];
    let checks: Vec<Value> = checks.into_iter().map(blocking).collect();
    fake.world().checks.insert(1, json!(checks));
    fake.world().statuses = vec!["INPROGRESS"];
    let pull = rig.update().await["pulls"][0].take();
    assert_eq!(pull["merge"], "no");
    let reasons = json!(["buildRunning", "needsApproval", "behind", "other"]);
    assert_eq!(
        (&pull["reasons"], &pull["said"]),
        (&reasons, &json!("new_rule"))
    );

    fake.world().checks.insert(1, json!([]));
    fake.world().to_review[0]["draft"] = json!(true);
    let pull = rig.update().await["pulls"][0].take();
    assert_eq!(
        (&pull["merge"], &pull["reasons"]),
        (&json!("no"), &json!(["draft"]))
    );
}

#[tokio::test]
async fn the_build() {
    for (states, build) in [
        (vec!["FAILED"], json!("failed")),
        (vec!["STOPPED"], json!("failed")),
        (vec!["INPROGRESS"], json!("running")),
        (vec!["SUCCESSFUL", "SUCCESSFUL"], json!("passed")),
        (vec![], Value::Null),
        (vec!["SUCCESSFUL", "INPROGRESS", "FAILED"], json!("failed")),
        (vec!["SUCCESSFUL", "INPROGRESS"], json!("running")),
        (vec!["SUCCESSFUL", "NEW"], Value::Null),
    ] {
        let (fake, rig) = one_pull();
        fake.world().statuses = states.clone();
        let list = rig.update().await;
        assert_eq!(list["pulls"][0]["build"], build, "{states:?}");
    }
    for (count, failed_at, pages, build) in [(150, 120, 2, "failed"), (400, 350, 3, "passed")] {
        let (fake, rig) = one_pull();
        let mut states = vec!["SUCCESSFUL"; count];
        states[failed_at] = "FAILED";
        fake.world().statuses = states;
        assert_eq!(rig.update().await["pulls"][0]["build"], build);
        assert_eq!(fake.asked(STATUSES).len(), pages);
    }
}

#[tokio::test]
async fn without_the_api() {
    for status in [401, 403] {
        for refused in [HEAD, STATUSES] {
            let (fake, rig) = one_pull();
            rig.update().await;
            fake.instead(refused, Err(refusal(status, "No")));
            fake.world().to_review[0]["updated_on"] = json!("2026-12-30T12:00:00+00:00");
            let list = rig.update().await;
            let pull = &list["pulls"][0];
            assert_eq!(*problem(&list), Value::Null);
            assert_eq!(
                (&pull["head"], &pull["build"]),
                (&Value::Null, &Value::Null)
            );
            assert_eq!(
                (&pull["merge"], &pull["target"]),
                (&json!("yes"), &json!("master"))
            );

            let asked = || fake.asked("/repositories/").len();
            let before = asked();
            rig.update().await;
            let nothing = Some(Details::default());
            assert_eq!(rig.pulls.details(KEY).await, nothing);
            assert_eq!(asked(), before);

            fake.as_usual(refused);
            fake.calls.set_sign_in("bitbucket", Some(2));
            until("the API to be asked again", || asked() > before).await;
            assert_eq!(rig.updated().await["pulls"][0]["head"], "5842fd26aaaa");
        }
    }
}

#[tokio::test]
async fn one_thing_is_missing() {
    let unreachable = || Err(CallError::Unreachable("The connection failed.".to_string()));
    let (fake, rig) = one_pull();
    for missing in [CHECKS, HEAD, STATUSES] {
        fake.instead(missing, unreachable());
    }
    let list = rig.update().await;
    let pull = &list["pulls"][0];
    assert_eq!(*problem(&list), Value::Null);
    assert_eq!(pull["merge"], "checking");
    for unknown in ["head", "build", "target"] {
        assert_eq!(pull[unknown], Value::Null, "{unknown}");
    }

    let (fake, rig) = one_pull();
    fake.world().statuses = vec!["SUCCESSFUL"];
    fake.world()
        .checks
        .insert(1, json!([blocking("resolved_tasks")]));
    let before = rig.update().await["pulls"].take();
    for missing in [CHECKS, HEAD, STATUSES] {
        fake.instead(missing, unreachable());
    }
    fake.world().to_review[0]["updated_on"] = json!("2026-12-30T10:00:01+00:00");
    assert_eq!(rig.update().await["pulls"], before);

    for unreadable in [
        json!([{ "blocking": false }]),
        json!({ "checks": [{ "blocking": false }] }),
        json!({ "values": [{ "type": "git_mergeability_check" }] }),
    ] {
        fake.instead(CHECKS, Ok(answer_with(unreadable)));
        assert_eq!(rig.update().await["pulls"], before);
    }
}

#[tokio::test]
async fn a_build_belongs_to_its_commit() {
    let (fake, rig) = one_pull();
    fake.world().statuses = vec!["SUCCESSFUL"];
    rig.update().await;
    {
        let mut world = fake.world();
        world.heads.insert(1, json!("77c1aa3b9d2e"));
        world.to_review[0]["updated_on"] = json!("2026-12-30T12:00:00+00:00");
    }
    fake.instead(STATUSES, Err(CallError::Unknown));
    let list = rig.update().await;
    let pull = &list["pulls"][0];
    assert_eq!(
        (&pull["head"], &pull["build"]),
        (&json!("77c1aa3b9d2e"), &Value::Null)
    );
}

#[tokio::test]
async fn asks_no_more_than_needed() {
    let (fake, rig) = one_pull();
    rig.update().await;
    fake.world().heads.insert(1, json!("77c1aa3b9d2e"));
    let list = rig.update().await;
    assert_eq!(list["pulls"][0]["head"], "5842fd26aaaa");
    assert_eq!(list["pulls"][0]["target"], "master");
    let counts = [
        HEAD,
        STATUSES,
        CHECKS,
        "atlassianUserInfo",
        "listBitbucketWorkspaces",
    ];
    assert_eq!(counts.map(|what| fake.asked(what).len()), [1, 2, 2, 1, 1]);

    fake.world().to_review[0]["updated_on"] = json!("2026-12-30T12:00:00+00:00");
    fake.instead(HEAD, Err(CallError::Unknown));
    let list = rig.update().await;
    assert_eq!(list["pulls"][0]["head"], "5842fd26aaaa");
    fake.as_usual(HEAD);
    let list = rig.update().await;
    assert_eq!(list["pulls"][0]["head"], "77c1aa3b9d2e");
    assert_eq!(fake.asked(HEAD).len(), 3);
}

#[tokio::test]
async fn too_many_questions_pause_the_host_but_keep_the_list() {
    let fake = Fake::with(&[row("acme/web-app", 1), row("acme/web-app", 2)]);
    let rig = fake.rig();
    fake.instead(CHECKS, Err(refusal(429, "Slow down")));
    let list = rig.update().await;
    assert_eq!(keys(&list).len(), 2);
    let told = "It was asked too often. The Hub tries again in 5 minutes.";
    assert_eq!(problem(&list), told);
    let asked = fake.calls.asked().len();
    rig.pulls.refresh(0);
    assert_eq!(rig.list()["updating"], false);
    assert_eq!(rig.pulls.details(KEY).await, Some(Details::default()));
    assert_eq!(fake.calls.asked().len(), asked);

    fake.as_usual(CHECKS);
    rig.clock.advance(5 * 60);
    assert_eq!(*problem(&rig.update().await), Value::Null);
}

#[tokio::test]
async fn odd_addresses() {
    for (url, shown) in [
        (
            "http://bitbucket.org/acme/web-app/pull-requests/1",
            Value::Null,
        ),
        (
            "https://evil.example/acme/web-app/pull-requests/1",
            Value::Null,
        ),
        (
            "https://bitbucket.org/acme/web-app/pull-requests/1",
            json!("https://bitbucket.org/acme/web-app/pull-requests/1"),
        ),
    ] {
        let (fake, rig) = one_pull();
        fake.world().to_review[0]["links"]["html"]["href"] = json!(url);
        let list = rig.update().await;
        assert_eq!(keys(&list), [KEY], "{url}");
        assert_eq!(list["pulls"][0]["url"], shown, "{url}");
    }
}

#[tokio::test]
async fn an_answer_it_cannot_read() {
    let (fake, rig) = one_pull();
    let before = rig.update().await["pulls"].take();
    let good = fake.world().to_review[0].clone();
    let address = |path: &str| json!({ "html": { "href": path } });
    for (field, value, path) in [
        ("id", json!("secret-1"), "data.values[].id"),
        ("id", Value::Null, "data.values[].id"),
        ("title", json!(5), "data.values[].title"),
        ("title", Value::Null, "data.values[].title"),
        (
            "updated_on",
            json!("secret-day"),
            "data.values[].updated_on",
        ),
        ("updated_on", Value::Null, "data.values[].updated_on"),
        ("links", Value::Null, "data.values[].links.html.href"),
        (
            "links",
            address("https://bitbucket.org/secret"),
            "data.values[].links.html.href",
        ),
        (
            "links",
            address("https://bitbucket.org/../secret/pull-requests/1"),
            "data.values[].links.html.href",
        ),
        (
            "links",
            address("https://bitbucket.org/acme/a?secret/pull-requests/1"),
            "data.values[].links.html.href",
        ),
    ] {
        let mut bad = good.clone();
        bad[field] = value.clone();
        fake.world().to_review = vec![good.clone(), bad];
        let list = rig.update().await;
        assert_eq!(
            *problem(&list),
            format!("the answer has no {path}"),
            "{field}: {value}"
        );
        assert_eq!(list["pulls"], before, "{field}: {value}");
        assert!(!list.to_string().contains("secret"), "{list}");
    }

    let (fake, rig) = one_pull();
    for (tool, data, path) in [
        ("atlassianUserInfo", json!({}), "data.accountId"),
        ("listBitbucketWorkspaces", json!({}), "data.values"),
        (
            "listBitbucketWorkspaces",
            json!({ "values": [{}] }),
            "data.values[].slug",
        ),
        (TO_REVIEW, json!({ "pulls": [] }), "data.values"),
    ] {
        fake.instead(tool, Ok(answer_with(data)));
        let list = rig.update().await;
        assert_eq!(*problem(&list), format!("the answer has no {path}"));
        assert_eq!(list["hosts"][0]["readAt"], Value::Null);
        fake.as_usual(tool);
    }

    let mut sparse = good.clone();
    for field in ["draft", "reviewers", "participants", "author"] {
        sparse.as_object_mut().unwrap().remove(field);
    }
    fake.world().to_review = vec![sparse];
    let list = rig.update().await;
    let pull = &list["pulls"][0];
    assert_eq!(list["hosts"][0]["readAt"], START);
    assert_eq!(
        (&pull["merge"], &pull["author"]),
        (&json!("yes"), &json!(""))
    );
    assert_eq!(
        (&pull["people"], &pull["canApprove"]),
        (&json!([]), &json!(true))
    );
}

#[tokio::test]
async fn one_that_is_not_the_users() {
    let fake = Fake::with(&[row("acme/web-app", 1)]);
    let at = ctx(&fake);
    assert!(Bitbucket.one(&at, &id(1)).await.unwrap().is_some());
    assert_eq!(Bitbucket.one(&at, &id(9)).await, Ok(None));
    let open = json!({ "state": "OPEN" });
    fake.instead(ONE_PULL, Ok(answer_with(open)));
    assert_eq!(Bitbucket.one(&at, &id(9)).await, Ok(None));
    fake.instead(HEAD, Ok(json!({ "source": null })));
    let deleted_fork = Bitbucket.one(&at, &id(1)).await.unwrap().unwrap();
    assert_eq!(deleted_fork.head, None);
    fake.instead(HEAD, Err(refusal(500, "Oops")));
    assert!(Bitbucket.one(&at, &id(1)).await.is_err());
    fake.instead(ONE_PULL, Ok(answer_with(json!({}))));
    let unreadable = HostError::Unreachable("the answer has no data.state".to_string());
    assert_eq!(Bitbucket.one(&at, &id(1)).await, Err(unreadable));
}

#[tokio::test]
async fn the_details() {
    let (fake, rig) = one_pull();
    assert_eq!(rig.pulls.details(KEY).await, None);
    rig.update().await;
    let file =
        |added: Value, removed: Value| json!({ "lines_added": added, "lines_removed": removed });
    let files = [
        file(json!(100), json!(4)),
        file(json!(20), json!(30)),
        file(Value::Null, Value::Null),
    ];
    fake.world().diffstat = json!({ "values": files, "size": 3 });
    let asked = || fake.asked(SIZE).len();
    let held = fake.calls.hold_all(SIZE);
    let read = async {
        until("the question", || asked() == 1).await;
        held.release();
    };
    let (one, two, ()) = tokio::join!(rig.pulls.details(KEY), rig.pulls.details(KEY), read);
    let details = |files, added, removed| {
        Some(Details {
            files,
            added,
            removed,
        })
    };
    let whole = details(Some(3), Some(120), Some(34));
    assert_eq!((one, two), (whole, whole));
    rig.update().await;
    assert_eq!(rig.pulls.details(KEY).await, whole);
    assert_eq!(asked(), 1);
    let path =
        "/repositories/acme/web-app/diffstat/5842fd26aaaa..0a1b2c3d4e5f?topic=true&pagelen=500";
    assert_eq!(fake.asked(SIZE)[0].what, path);
    let json = serde_json::to_value(whole).unwrap();
    assert_eq!(json, json!({ "files": 3, "added": 120, "removed": 34 }));

    let push = |head: &str, minute: u8| {
        let mut world = fake.world();
        world.heads.insert(1, json!(head));
        world.to_review[0]["updated_on"] = json!(format!("2026-12-30T12:{minute:02}:00+00:00"));
    };
    push("77c1aa3b9d2e", 1);
    rig.update().await;
    fake.instead(SIZE, Err(CallError::Unknown));
    assert_eq!(rig.pulls.details(KEY).await, details(None, None, None));
    fake.as_usual(SIZE);
    fake.instead("destination.commit.hash", Ok(json!({ "source": null })));
    assert_eq!(rig.pulls.details(KEY).await, details(None, None, None));
    fake.as_usual("destination.commit.hash");
    let next = "https://api.bitbucket.org/next";
    let files = [file(json!(1), json!(1))];
    fake.world().diffstat = json!({ "values": files, "size": 900, "next": next });
    assert_eq!(rig.pulls.details(KEY).await, details(Some(900), None, None));
    assert_eq!(asked(), 3);
    assert_eq!(rig.pulls.details("bitbucket:acme/web-app:9").await, None);
}
