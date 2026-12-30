#![cfg(feature = "testing")]

mod common;

use std::time::Duration;

use common::*;
use hub_services::Reason;
use serde_json::{Value, json};

const PULLS: &str = "/repositories/acme/web-app/pullrequests?pagelen=50";

fn signed_in(hooks: Hooks) -> (TestCore, String, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(Hooks {
        services: Some(vec![fake.service_with_api("jira")]),
        ..hooks
    });
    fake.sign_in(&core, &cookie);
    (core, cookie, fake)
}

fn send(core: &TestCore, body: Option<Value>) -> Result<Value, ServiceError> {
    core.rt
        .block_on(core.state().services.send("jira", PULLS, body))
}

fn number(core: &TestCore) -> Option<u64> {
    core.state().services.sign_in_number("jira")
}

fn refused(status: u16) -> Result<Value, ServiceError> {
    let said = format!("error {status}");
    let status = Some(status);
    Err(ServiceError::Refused { status, said })
}

#[test]
fn asks_the_api() {
    let (core, _, fake) = signed_in(Hooks::default());
    call(&core, "x", json!({})).unwrap();
    let token = fake.calls()[0].token.clone();
    let answer = json!({ "size": 1 });
    let body = json!({ "close": true });
    for (method, body) in [("GET", None), ("POST", Some(body))] {
        fake.answer_next(Step::Api, Reply::Result(answer.clone()));
        assert_eq!(send(&core, body.clone()), Ok(answer.clone()));
        let seen = fake.seen(Step::Api).pop().unwrap();
        assert_eq!(seen.method, method);
        assert_eq!(seen.path, format!("/api{PULLS}"));
        assert_eq!(seen.body, body.unwrap_or_default());
        let bearer = format!("Bearer {token}");
        assert_eq!(seen.header("authorization"), Some(bearer.as_str()));
    }
    for status in [200, 204] {
        fake.answer_next(Step::Api, Reply::Status(status));
        assert_eq!(send(&core, None), Ok(Value::Null), "{status}");
    }
}

#[test]
fn a_refused_token() {
    let (mut core, _, fake) = signed_in(Hooks::default());
    let counts = |fake: &FakeService| (fake.seen(Step::Renew).len(), fake.seen(Step::Api).len());
    fake.expire();
    assert_eq!(send(&core, None), Ok(json!({})));
    assert_eq!(counts(&fake), (1, 2));

    for _ in 0..2 {
        fake.answer_next(Step::Api, Reply::Status(401));
    }
    assert_eq!(send(&core, None), refused(401));
    assert_eq!(counts(&fake), (2, 4));
    assert_eq!(status(&core).state, ServiceState::Connected);
    call(&core, "x", json!({})).unwrap();

    core.clock.advance(3600);
    assert_eq!(send(&core, None), Ok(json!({})));
    assert_eq!(counts(&fake), (3, 5));

    let forget = "UPDATE service_sign_ins SET refresh_token = NULL";
    core.db().execute(forget, []).unwrap();
    core.restart();
    fake.answer_next(Step::Api, Reply::Status(401));
    assert_eq!(send(&core, None), refused(401));
    assert_eq!(counts(&fake), (3, 6));
    assert_eq!(status(&core).state, ServiceState::Connected);
    call(&core, "x", json!({})).unwrap();
}

#[test]
fn what_goes_wrong() {
    let unreachable = |reason| Err(ServiceError::Unreachable(reason));
    let (core, _, fake) = start_with_jira();
    let without_api = send(&core, None).unwrap_err();
    assert!(
        matches!(without_api, ServiceError::Refused { status: None, .. }),
        "{without_api:?}"
    );
    assert!(fake.seen(Step::Api).is_empty());

    let fake = FakeService::start();
    let (core, _) = start(with(&[fake.service_with_api("jira")]));
    assert_eq!(send(&core, None), Err(ServiceError::NotConnected));
    let (core, _, ended) = signed_in(Hooks::default());
    end_sign_in(&core, &ended);
    assert_eq!(send(&core, None), Err(ServiceError::SignInAgain));
    for fake in [fake, ended] {
        assert!(fake.seen(Step::Api).is_empty());
    }

    let (core, _, fake) = signed_in(Hooks {
        call_limit: Some(Duration::from_secs(1)),
        ..Hooks::default()
    });
    let post = || Some(json!({}));
    for status in [403, 404, 429] {
        for body in [None, post()] {
            fake.answer_next(Step::Api, Reply::Status(status));
            assert_eq!(send(&core, body), refused(status));
        }
    }
    for (reply, reason) in [
        (Reply::Status(500), Reason::Status(500)),
        (Reply::Drop, Reason::Failed),
        (Reply::Garbled, Reason::Garbled),
        (Reply::Redirect(302), Reason::Redirect),
    ] {
        fake.answer_next(Step::Api, reply.clone());
        assert_eq!(send(&core, None), unreachable(reason), "{reply:?}");
        fake.answer_next(Step::Api, reply.clone());
        assert_eq!(send(&core, post()), Err(ServiceError::Unknown), "{reply:?}");
    }
    for body in [None, post()] {
        fake.answer_next(Step::Api, Reply::Redirect(307));
        assert_eq!(send(&core, body), unreachable(Reason::Redirect));
    }
    let before = fake.seen(Step::Api).len();
    let held = [fake.hold(Step::Api), fake.hold(Step::Api)];
    assert_eq!(send(&core, None), unreachable(Reason::Timeout));
    assert_eq!(send(&core, post()), Err(ServiceError::Unknown));
    drop(held);
    assert_eq!(fake.seen(Step::Api).len(), before + 2);
    assert_eq!(fake.elsewhere(), 0);
    assert!(!core_log(&core).contains("web-app"));
}

#[test]
fn the_number_of_a_sign_in() {
    let fake = FakeService::start();
    let (mut core, cookie) = start(with(&[fake.service_with_api("jira")]));
    assert_eq!(number(&core), None);
    fake.sign_in(&core, &cookie);
    let first = number(&core);
    assert!(first.is_some());

    fake.expire();
    send(&core, None).unwrap();
    assert_eq!(fake.seen(Step::Renew).len(), 1);
    assert_eq!(number(&core), first);
    let body = json!({ "set": { "getJiraIssue": "off" } }).to_string();
    let path = "/api/services/jira/tools";
    let r = browser(&core, &cookie, "PUT", path, Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(number(&core), first);

    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(number(&core), None);
    fake.sign_in(&core, &cookie);
    let second = number(&core);
    assert!(second.is_some() && second != first);

    core.restart();
    assert_eq!(number(&core), Some(0));
    end_sign_in(&core, &fake);
    assert_eq!(number(&core), None);
}
