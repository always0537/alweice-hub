use hub_base::clock::Clock;
use hub_base::testing::{START, wait_until};
use hub_live::tool::{Approved, Decision, Place};
use serde_json::json;

use super::*;
use crate::settings::Setting;
use crate::status::{AccountStatus, ServiceState};
use crate::testing::one_service::OneService;
use crate::testing::{Reply, Step, tool};

#[test]
fn a_star_is_every_item() {
    let value = json!({ "a": [{ "b": 1 }, { "c": 2 }, { "b": [3, 4] }] });
    assert_eq!(pick(&value, "/a/*/b"), [&json!(1), &json!([3, 4])]);
    assert_eq!(pick(&value, "/a/0/b"), [&json!(1)]);
    assert!(pick(&value, "/a/*/x").is_empty() && pick(&value, "/x/*").is_empty());
}

#[test]
fn the_first_line_is_the_first_with_words() {
    assert_eq!(
        first_line("\n  Mei Lin \r\nLead"),
        Some("Mei Lin".to_string())
    );
    assert_eq!(first_line(" \n"), None);
}

#[test]
fn arguments_are_filled_with_what_was_kept() {
    let Value::Object(args) = json!({ "id": "{cloudId}", "n": 1, "text": "a {b}" }) else {
        unreachable!()
    };
    assert_eq!(filled(&args, &BTreeMap::new()), None);
    let kept = BTreeMap::from([("cloudId".to_string(), json!("c"))]);
    let expected = json!({ "id": "c", "n": 1, "text": "a {b}" });
    assert_eq!(filled(&args, &kept), Some(expected));
}

const TOOLS: [&str; 4] = [
    "getAccessibleAtlassianResources",
    "getJiraCurrentUser",
    "getJiraIssue",
    "createJiraIssue",
];

fn names(one: &OneService) -> Option<Vec<String>> {
    let catalog = one.services().catalog();
    let jira = catalog.first()?;
    assert_eq!((jira.id.as_str(), jira.name.as_str()), ("jira", "Jira"));
    let name = |tool: &Value| tool["name"].as_str().unwrap().to_string();
    Some(jira.tools.iter().map(name).collect())
}

fn refresh(one: &OneService) {
    one.core.clock.advance(1);
    let now = one.core.clock.now();
    one.services().refresh();
    wait_until("the list", || one.status().listed_at == Some(now));
}

fn list(names: &[&str]) -> Reply {
    let tools: Vec<_> = names.iter().map(|name| tool(name)).collect();
    Reply::Result(json!({ "tools": tools }))
}

#[test]
fn after_signing_in() {
    let one = OneService::jira();
    let held = one.fake.hold(Step::List);
    one.sign_in();
    assert_eq!(one.told(), 1);
    held.reached();
    let now = one.status();
    assert_eq!(now.state, ServiceState::Connected);
    let shown = (now.signed_in_as, now.sites.len(), now.listed_at);
    assert_eq!(shown, (None, 0, None));
    held.release();
    wait_until("the list", || one.told() == 2);
    let now = one.status();
    assert_eq!(now.signed_in_as.as_deref(), Some("Mei Lin"));
    assert_eq!(now.sites, ["example.atlassian.net"]);
    assert_eq!(now.listed_at, Some(START));
    assert_eq!(names(&one).unwrap(), TOOLS);
    let looked = one.fake.seen(Step::Account).len();
    assert_eq!((looked, one.fake.calls().len()), (2, 0));
    one.sign_out();
    assert_eq!(one.told(), 3);

    let bus = one.services().0.bus.upgrade().unwrap();
    let mut events = bus.subscribe(0, None);
    one.core.rt.block_on(async {
        assert_eq!(events.next().await.unwrap().kind, "hello");
        for _ in 0..3 {
            let event = events.next().await.unwrap();
            let told = (event.kind.as_str(), &event.data);
            assert_eq!(told, ("services.changed", &json!({})));
        }
    });
}

#[test]
fn only_a_change_is_told() {
    let one = OneService::signed_in();
    assert_eq!(one.told(), 2);
    one.fake.set_tools(["a", "b"].map(tool).to_vec());
    refresh(&one);
    assert_eq!(names(&one).unwrap(), ["a", "b"]);
    wait_until("the change to be told", || one.told() == 3);
    refresh(&one);
    assert_eq!(one.fake.seen(Step::Account).len(), 2);
    one.sign_out();
    assert_eq!(one.told(), 4);
}

#[test]
fn a_list_that_cannot_be_read() {
    let mut one = OneService::signed_in();
    let before = one.status();
    for (reply, problem) in [
        (Reply::Drop, "The connection failed."),
        (
            Reply::RpcError("Not today".to_string()),
            "It refused: Not today.",
        ),
        (Reply::Redirect(307), "It sent the Hub to another address."),
    ] {
        one.fake.answer_next(Step::List, reply);
        one.services().refresh();
        let problem = Some(problem.to_string());
        wait_until("the problem", || one.status().list_problem == problem);
        one.core.restart();
        let expected = AccountStatus {
            list_problem: problem,
            ..before.clone()
        };
        assert_eq!(one.status(), expected);
        assert_eq!(names(&one).unwrap(), TOOLS);
    }
    assert_eq!(one.fake.elsewhere(), 0);
    refresh(&one);
    assert_eq!(one.status().list_problem, None);
}

#[test]
fn asked_while_reading_reads_once_more() {
    let one = OneService::signed_in();
    let lists = || one.fake.seen(Step::List).len();
    let before = lists();
    one.fake.answer_next(Step::List, list(&["first"]));
    let [first, second] = [Step::List; 2].map(|step| one.fake.hold(step));
    one.services().refresh();
    first.reached();
    for _ in 0..5 {
        one.services().refresh();
    }
    assert_eq!(lists(), before + 1);
    first.release();
    second.reached();
    assert_eq!(names(&one).unwrap(), ["first"]);
    one.fake.set_tools(vec![tool("second")]);
    second.release();
    wait_until("the second list", || names(&one).unwrap() == ["second"]);
    refresh(&one);
    assert_eq!(lists(), before + 3);
}

#[test]
fn without_an_account_line() {
    let text = |text: &str, is_error: bool| {
        let content = json!([{ "type": "text", "text": text }]);
        Reply::Result(json!({ "content": content, "isError": is_error }))
    };
    let site = "{\"data\":{\"resources\":[{\"cloudId\":\"c\",\"url\":\"https://a.example\"}]}}";
    let nothing = || text("{\"data\":{}}", false);
    let gone = || Reply::RpcError("Unknown tool".to_string());
    let listed = |one: &OneService| {
        one.sign_in();
        wait_until("the list", || one.status().listed_at.is_some());
    };
    for (sites, account, shown) in [
        (gone(), None, None),
        (text(site, true), None, None),
        (nothing(), None, None),
        (text(site, false), Some(gone()), Some("a.example")),
        (text(site, false), Some(nothing()), Some("a.example")),
    ] {
        let one = OneService::jira();
        for reply in [Some(sites), account].into_iter().flatten() {
            one.fake.answer_next(Step::Account, reply);
        }
        listed(&one);
        let now = one.status();
        assert_eq!(now.state, ServiceState::Connected);
        assert_eq!((now.signed_in_as, now.list_problem), (None, None));
        assert_eq!(now.sites, Vec::from_iter(shown));
        assert_eq!(names(&one).unwrap(), TOOLS);
    }

    let one = OneService::start(|fake| Service {
        sites: None,
        account: None,
        ..fake.service()
    });
    listed(&one);
    assert!(one.fake.seen(Step::Account).is_empty());
}

#[test]
fn another_account_starts_clean() {
    let place = Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: None,
    };
    for works in [true, false] {
        let one = OneService::signed_in();
        let services = one.services();
        let set = |tool: &str, setting| {
            let set = [(tool.to_string(), setting)].into();
            one.core
                .rt
                .block_on(services.set_tools(&one.slot().id, set))
                .unwrap();
        };
        set("getJiraIssue", Setting::Ask);
        set("createJiraIssue", Setting::Off);
        let tool_name = "jira_getJiraIssue";
        let approved = Some(Approved::Session);
        let call = services.call_as("local", "s1", &place, tool_name, json!({}), approved);
        one.core.rt.block_on(call);
        let decide = || services.decide("local", "s1", &place, tool_name);
        assert_eq!(decide(), Decision::Go);
        assert_eq!(one.count("service_allowed"), 1);

        one.fake.set_account("Ana Diaz", "https://other.example");
        one.fake.set_tools(vec![tool("new")]);
        if !works {
            one.fake.answer_next(Step::List, Reply::Status(503));
        }
        let held = one.fake.hold(Step::List);
        one.sign_in();
        held.reached();
        let now = one.status();
        assert_eq!((now.signed_in_as, now.sites.len()), (None, 0));
        assert_eq!(decide(), Decision::Ask);
        assert_eq!(one.count("service_allowed"), 0);
        assert_eq!(one.count("service_tools"), 2);
        assert_eq!(names(&one).unwrap(), TOOLS);
        held.release();
        if works {
            wait_until("the account", || one.status().signed_in_as.is_some());
            let now = one.status();
            assert_eq!(now.signed_in_as.as_deref(), Some("Ana Diaz"));
            assert_eq!(now.sites, ["other.example"]);
            assert_eq!(names(&one).unwrap(), ["new"]);
        } else {
            let problem = Some("It answered with error 503.".to_string());
            wait_until("the problem", || one.status().list_problem == problem);
            assert_eq!(names(&one).unwrap(), TOOLS);
        }
    }
}

#[test]
fn a_list_of_an_earlier_sign_in_is_dropped() {
    for (sign_out, after_the_read) in [(true, true), (true, false), (false, false)] {
        let one = OneService::signed_in();
        let of_the_old = list(&["of the old sign-in"]);
        one.fake.answer_next(Step::List, of_the_old);
        let old = one.fake.hold(Step::List);
        one.services().refresh();
        old.reached();
        let new = one.fake.hold(Step::List);
        one.fake.set_tools(vec![tool("new")]);
        if sign_out {
            one.sign_out();
            assert_eq!((names(&one), one.count("service_sign_ins")), (None, 0));
        }
        if after_the_read {
            old.release();
        }
        one.sign_in();
        old.release();
        new.reached();
        let kept: &[&str] = if sign_out { &[] } else { &TOOLS };
        assert_eq!(names(&one).unwrap(), kept);
        new.release();
        wait_until("the new list", || names(&one).unwrap() == ["new"]);
    }
}

#[test]
fn what_the_catalog_has() {
    let mut one = OneService::jira();
    assert_eq!(names(&one), None);
    one.sign_in_and_list();
    let catalog = one.services().catalog();
    assert_eq!(*catalog[0].tools, TOOLS.map(tool));

    one.end_sign_in();
    assert_eq!(one.services().catalog(), catalog);
    one.core.restart();
    assert_eq!(one.services().catalog(), catalog);
}

#[test]
fn who_signed_in_before_is_read_with_the_next_list() {
    let mut one = OneService::signed_in();
    let forget = "UPDATE service_sign_ins SET identity = NULL";
    one.core.db().execute(forget, []).unwrap();
    one.core.restart();
    let looked = one.fake.seen(Step::Account).len();
    refresh(&one);
    let identity = one.slot().sign_in().unwrap().identity;
    assert_eq!(identity.as_deref(), Some("1"));
    assert_eq!(one.fake.seen(Step::Account).len(), looked + 2);
    refresh(&one);
    assert_eq!(one.fake.seen(Step::Account).len(), looked + 2);
    one.services().0.db.call_blocking(|_| Ok(())).unwrap();
    assert_eq!(one.told(), 0);
}
