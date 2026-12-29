#![cfg(feature = "testing")]

//! Keeping the tools, the account and the sites of a service.

mod common;

use std::time::Duration;

use common::*;
use hub_base::clock::Clock;
use serde_json::json;

const TOOLS: [&str; 4] = [
    "getAccessibleAtlassianResources",
    "getJiraCurrentUser",
    "getJiraIssue",
    "createJiraIssue",
];

/// Signed in, everything read.
fn listed() -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = start_with_jira();
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    (core, cookie, fake)
}

/// The number of the next event about the services. Nothing else is on this bus, so it is also how
/// many there were.
fn next_change(socket: &mut Socket) -> u64 {
    let event = next(socket);
    assert_eq!(event["type"], "services.changed", "{event}");
    assert_eq!(event["data"], json!({}));
    event["seq"].as_u64().unwrap()
}

fn events(core: &TestCore, cookie: &str) -> Socket {
    let mut socket = try_connect(core, "since=0", &[("Cookie", cookie)]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Reads the list again and waits for the end of it.
fn refresh(core: &TestCore) {
    core.clock.advance(1);
    let now = core.clock.now();
    core.state().services.refresh();
    wait_until("the list", || status(core).listed_at == Some(now));
}

fn list(names: &[&str]) -> Reply {
    let tools: Vec<_> = names.iter().map(|name| tool(name)).collect();
    Reply::Result(json!({ "tools": tools }))
}

#[test]
fn after_signing_in() {
    let (core, cookie, fake) = start_with_jira();
    let mut socket = events(&core, &cookie);
    let held = fake.hold(Step::List);
    fake.sign_in(&core, &cookie);
    assert_eq!(next_change(&mut socket), 1);
    held.reached();
    let now = status(&core);
    assert_eq!(now.state, ServiceState::Connected);
    assert_eq!(
        (now.account, now.sites.len(), now.listed_at),
        (None, 0, None)
    );
    held.release();
    assert_eq!(next_change(&mut socket), 2);
    let now = status(&core);
    assert_eq!(now.account.as_deref(), Some("Mei Lin"));
    assert_eq!(now.sites, ["example.atlassian.net"]);
    assert_eq!(now.listed_at, Some(START));
    assert_eq!(tools(&core).unwrap(), TOOLS);
    // The Hub's own calls are not the agents'.
    assert_eq!((fake.seen(Step::Account).len(), fake.calls().len()), (2, 0));
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(next_change(&mut socket), 3);
}

#[test]
fn only_a_change_is_told() {
    let (core, cookie, fake) = listed();
    let mut socket = events(&core, &cookie);
    assert_eq!((next_change(&mut socket), next_change(&mut socket)), (1, 2));
    fake.set_tools(["a", "b"].map(tool).to_vec());
    refresh(&core);
    assert_eq!(next_change(&mut socket), 3);
    assert_eq!(tools(&core).unwrap(), ["a", "b"]);
    refresh(&core);
    // Whose account it is was known.
    assert_eq!(fake.seen(Step::Account).len(), 2);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(next_change(&mut socket), 4);
}

#[test]
fn a_list_that_cannot_be_read() {
    let (mut core, _, fake) = listed();
    let before = status(&core);
    for (reply, problem) in [
        (Reply::Drop, "The connection failed."),
        (
            Reply::RpcError("Not today".to_string()),
            "It refused: Not today.",
        ),
        (Reply::Redirect(307), "It sent the Hub to another address."),
    ] {
        fake.answer_next(Step::List, reply);
        core.state().services.refresh();
        let problem = Some(problem.to_string());
        wait_until("the problem", || status(&core).list_problem == problem);
        core.restart();
        let expected = ServiceStatus {
            list_problem: problem,
            ..before.clone()
        };
        assert_eq!(status(&core), expected);
        assert_eq!(tools(&core).unwrap(), TOOLS);
    }
    assert_eq!(fake.elsewhere(), 0);
    refresh(&core);
    assert_eq!(status(&core).list_problem, None);
}

#[test]
fn asked_while_reading_reads_once_more() {
    let (core, _, fake) = listed();
    let before = fake.seen(Step::List).len();
    fake.answer_next(Step::List, list(&["first"]));
    let (first, second) = (fake.hold(Step::List), fake.hold(Step::List));
    core.state().services.refresh();
    first.reached();
    for _ in 0..5 {
        core.state().services.refresh();
    }
    assert_eq!(fake.seen(Step::List).len(), before + 1);
    first.release();
    second.reached();
    assert_eq!(tools(&core).unwrap(), ["first"]);
    fake.set_tools(vec![tool("second")]);
    second.release();
    wait_until("the second list", || tools(&core).unwrap() == ["second"]);
    // A third would have come before this one.
    refresh(&core);
    assert_eq!(fake.seen(Step::List).len(), before + 3);
}

#[test]
fn without_an_account_line() {
    let text = |text: &str, is_error: bool| {
        let content = json!([{ "type": "text", "text": text }]);
        Reply::Result(json!({ "content": content, "isError": is_error }))
    };
    let site = "{\"data\":{\"resources\":[{\"cloudId\":\"c\",\"url\":\"https://a.example\"}]}}";
    let gone = || Reply::RpcError("Unknown tool".to_string());
    for (sites, account, shown) in [
        (gone(), None, None),
        (text(site, true), None, None),
        (text("{\"data\":{}}", false), None, None),
        (text(site, false), Some(gone()), Some("a.example")),
        (
            text(site, false),
            Some(text("{\"data\":{}}", false)),
            Some("a.example"),
        ),
    ] {
        let (core, cookie, fake) = start_with_jira();
        fake.answer_next(Step::Account, sites);
        if let Some(account) = account {
            fake.answer_next(Step::Account, account);
        }
        fake.sign_in(&core, &cookie);
        wait_until("the list", || status(&core).listed_at.is_some());
        let now = status(&core);
        assert_eq!(now.state, ServiceState::Connected);
        assert_eq!((now.account, now.list_problem), (None, None));
        assert_eq!(now.sites, Vec::from_iter(shown));
        assert_eq!(tools(&core).unwrap(), TOOLS);
    }

    let fake = FakeService::start();
    let (core, cookie) = start(with(&[Service {
        sites: None,
        account: None,
        ..fake.service()
    }]));
    fake.sign_in(&core, &cookie);
    wait_until("the list", || status(&core).listed_at.is_some());
    assert!(fake.seen(Step::Account).is_empty());
}

#[test]
fn no_secret_gets_out() {
    let (core, cookie, fake) = start_with_jira();
    let mut said = String::new();
    let mut note = |r: Resp| {
        said += &format!("{:?} {}\n", r.headers, r.body);
        r.status
    };
    let url = page(&core, &cookie);
    assert_eq!(note(come_back(&core, &cookie, &fake, &url)), 200);
    wait_until_listed(&core);
    call(&core, "x", json!({})).unwrap();
    fake.expire();
    call(&core, "x", json!({})).unwrap();
    for reply in [
        Reply::Status(403),
        Reply::Status(500),
        Reply::RpcError("No".to_string()),
        Reply::Redirect(307),
        Reply::Drop,
        Reply::Garbled,
    ] {
        for step in [Step::Call, Step::List] {
            fake.answer_next(step, reply.clone());
        }
        call(&core, "x", json!({})).unwrap_err();
        core.state().services.refresh();
        wait_until("the list to fail", || status(&core).list_problem.is_some());
        refresh(&core);
        fake.expire();
        fake.answer_next(Step::Renew, reply.clone());
        call(&core, "x", json!({})).unwrap_err();
        fake.answer_next(Step::Exchange, reply);
        let url = page(&core, &cookie);
        assert_eq!(note(come_back(&core, &cookie, &fake, &url)), 424);
        call(&core, "x", json!({})).unwrap();
    }
    fake.expire();
    fake.answer_next(
        Step::Renew,
        Reply::OAuthError("invalid_grant".to_string(), "No".to_string()),
    );
    call(&core, "x", json!({})).unwrap_err();
    note(connect(&core, &cookie));
    fake.sign_in(&core, &cookie);
    fake.answer_next(Step::Revoke, Reply::Status(500));
    assert_eq!(note(disconnect(&core, &cookie)), 204);
    wait_until("the revocation in the log", || {
        core_log(&core).contains("revoke:")
    });

    said += &core_log(&core);
    let secrets = fake.secrets();
    // Each token, code and verifier of two sign-ins and some renewals.
    assert!(secrets.len() > 20);
    for secret in secrets {
        assert!(!said.contains(&secret), "{secret} in {said}");
    }
}

#[test]
fn a_callback_that_takes_too_long() {
    let fake = FakeService::start();
    let (core, cookie) = start(Hooks {
        callback_limit: Some(Duration::from_secs(1)),
        ..with(&[fake.service()])
    });
    let mut socket = events(&core, &cookie);
    let held = fake.hold(Step::Exchange);
    let url = page(&core, &cookie);
    let r = come_back(&core, &cookie, &fake, &url);
    let message =
        "Jira is slow to answer. Wait a minute. If you are still not signed in, try again.";
    assert_error(&r, 424, "SERVICE_FAILED", message);
    assert_eq!(status(&core).state, ServiceState::Off);
    held.release();
    assert_eq!(next_change(&mut socket), 1);
    assert_eq!(status(&core).state, ServiceState::Connected);
    assert_eq!(kept_refresh_token(&core), Some(fake.newest_refresh_token()));
}

#[test]
fn another_account_starts_clean() {
    for works in [true, false] {
        let (core, cookie, fake) = listed();
        add_settings(&core);
        fake.set_account("Ana Diaz", "https://other.example");
        fake.set_tools(vec![tool("new")]);
        if !works {
            fake.answer_next(Step::List, Reply::Status(503));
        }
        let held = fake.hold(Step::List);
        fake.sign_in(&core, &cookie);
        held.reached();
        let now = status(&core);
        assert_eq!((now.account, now.sites.len()), (None, 0));
        assert_eq!(settings(&core), (vec!["x".to_string()], 1));
        assert_eq!(tools(&core).unwrap(), TOOLS);
        held.release();
        if works {
            wait_until_listed(&core);
            let now = status(&core);
            assert_eq!(now.account.as_deref(), Some("Ana Diaz"));
            assert_eq!(now.sites, ["other.example"]);
            assert_eq!(tools(&core).unwrap(), ["new"]);
        } else {
            let problem = Some("It answered with error 503.".to_string());
            wait_until("the problem", || status(&core).list_problem == problem);
            assert_eq!(tools(&core).unwrap(), TOOLS);
        }
    }
}

#[test]
fn a_list_of_an_earlier_sign_in_is_dropped() {
    // How the user leaves while the list is read: signs out, and signs in only once the read is
    // over or before; or signs in again without signing out.
    for (sign_out, after_the_read) in [(true, true), (true, false), (false, false)] {
        let (core, cookie, fake) = listed();
        fake.answer_next(Step::List, list(&["of the old sign-in"]));
        let old = fake.hold(Step::List);
        core.state().services.refresh();
        old.reached();
        let new = fake.hold(Step::List);
        fake.set_tools(vec![tool("new")]);
        if sign_out {
            assert_eq!(disconnect(&core, &cookie).status, 204);
            assert_eq!((tools(&core), count(&core, "service_sign_ins")), (None, 0));
        }
        if after_the_read {
            old.release();
        }
        fake.sign_in(&core, &cookie);
        old.release();
        // The next read starts only after the old one was dealt with.
        new.reached();
        let kept: &[&str] = if sign_out { &[] } else { &TOOLS };
        assert_eq!(tools(&core).unwrap(), kept);
        new.release();
        wait_until("the new list", || tools(&core).unwrap() == ["new"]);
    }
}

#[test]
fn what_the_catalog_has() {
    let (mut core, cookie, fake) = start_with_jira();
    assert_eq!(tools(&core), None);
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    let catalog = core.state().services.catalog();
    assert_eq!(*catalog[0].tools, TOOLS.map(tool));

    fake.expire();
    let reply = Reply::OAuthError("invalid_grant".to_string(), "No".to_string());
    fake.answer_next(Step::Renew, reply);
    call(&core, "x", json!({})).unwrap_err();
    assert_eq!(status(&core).state, ServiceState::SignInAgain);
    assert_eq!(core.state().services.catalog(), catalog);
    core.restart();
    assert_eq!(core.state().services.catalog(), catalog);
}
