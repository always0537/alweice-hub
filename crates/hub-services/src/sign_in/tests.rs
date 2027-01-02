use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hub_base::testing::wait_until;
use serde_json::json;

use super::*;
use crate::Hooks;
use crate::service::Service;
use crate::status::ServiceState;
use crate::testing::one_service::{
    BROWSER, ORIGIN, OneService, app_with_secret, is_over, query, reached,
};
use crate::testing::{FakeService, Part, Reply, Seen, Step, state_of};

fn ended_grant(has_endpoint: bool) -> (FakeService, Seen) {
    let one = OneService::start(|fake| Service {
        revoke_grant_url: Some(fake.own_grant_url()),
        ..app_with_secret(fake.service())
    });
    if !has_endpoint {
        one.fake.without(Part::Revocation);
    }
    one.enter("12/34?5", Some("me")).unwrap();
    one.sign_in();
    let (services, slot) = (one.services(), one.slot());
    one.core.rt.block_on(services.sign_out(&slot)).unwrap();
    let revoked = || one.fake.seen(Step::Revoke);
    wait_until("the revocation", || !revoked().is_empty());
    let seen = revoked().remove(0);
    (one.fake, seen)
}

#[test]
fn ending_the_grant_where_the_service_says() {
    let (fake, seen) = ended_grant(false);
    assert_eq!(seen.path, "/applications/12%2F34%3F5/grant");
    let basic = format!("Basic {}", STANDARD.encode("12/34?5:me"));
    assert_eq!(seen.header("authorization"), Some(basic.as_str()));
    assert_eq!(seen.header("content-type"), Some("application/json"));
    let body = json!({ "access_token": fake.newest_access_token() });
    assert_eq!(seen.body, body);

    let (fake, seen) = ended_grant(true);
    assert_eq!(seen.path, "/revoke");
    assert_eq!(seen.body["token"], fake.newest_refresh_token());
}

#[test]
fn an_answer_from_another_address() {
    let one = OneService::start(|fake| fake.service());
    let another = format!("{}/", one.fake.issuer());
    let code = |issuer: Option<&str>| {
        let url = one.connect().unwrap();
        let code = Returned::Code(Secret(one.fake.authorize(&url)));
        one.come_back_with(&url, issuer, code)
    };
    assert_eq!(code(Some(&another)), Ok(()));

    one.fake.name_issuer();
    assert_eq!(code(Some(&one.fake.issuer())), Ok(()));
    assert_eq!(code(None), Ok(()));
    let exchanges = one.fake.seen(Step::Exchange).len();
    assert_eq!(code(Some(&another)), Err(SignInError::AnotherAddress));
    let denied = Returned::Error {
        code: "access_denied".to_string(),
        description: None,
    };
    let url = one.connect().unwrap();
    let refused = one.come_back_with(&url, Some(&another), denied);
    assert_eq!(refused, Err(SignInError::AnotherAddress));
    assert_eq!(one.fake.seen(Step::Exchange).len(), exchanges);
}

fn unsupported<T>() -> Result<T, SignInError> {
    Err(SignInError::Unsupported)
}

fn client_of(url: &str) -> String {
    query(url, "client_id").unwrap().to_string()
}

fn error(code: &str, description: Option<&str>) -> Returned {
    Returned::Error {
        code: code.to_string(),
        description: description.map(str::to_string),
    }
}

fn no_client() -> Reply {
    Reply::OAuthError("invalid_client".to_string(), "Who?".to_string())
}

#[test]
fn connect_gives_the_sign_in_page() {
    let one = OneService::jira();
    let url = one.connect().unwrap();
    let service = one.fake.service();
    let base = service.url.replace("/mcp", "");
    assert!(url.starts_with(&format!("{base}/authorize?")), "{url}");
    let back = format!("{ORIGIN}/services/callback");
    let registered = &one.fake.seen(Step::Register)[0].body;
    assert_eq!(
        *registered,
        json!({
            "client_name": "Alweice",
            "redirect_uris": [back],
            "response_types": ["code"],
            "grant_types": ["authorization_code", "refresh_token"],
            "token_endpoint_auth_method": "none",
        })
    );
    let coded = |text: &str| text.replace(':', "%3A").replace('/', "%2F");
    let scope = coded(&service.scopes.join("%20"));
    for (name, value) in [
        ("response_type", "code"),
        ("redirect_uri", &coded(&back)),
        ("scope", &scope),
        ("resource", &coded(&service.url)),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(query(&url, name), Some(value), "{name} in {url}");
    }
    assert!(client_of(&url).starts_with("client-"));
    let base64_of_32_bytes = 43;
    for name in ["state", "code_challenge"] {
        let length = query(&url, name).unwrap().len();
        assert_eq!(length, base64_of_32_bytes, "{name} in {url}");
    }
}

#[test]
fn each_address_registers_once() {
    let one = OneService::jira();
    let origins = [
        "http://localhost:7801",
        "http://127.0.0.1:7801",
        "https://hub.example",
    ];
    let press = || origins.map(|origin| client_of(&one.connect_from(origin).unwrap()));
    assert_eq!(press(), press());
    let registered = one.fake.seen(Step::Register).into_iter();
    let addresses: Vec<_> = registered
        .map(|seen| seen.body["redirect_uris"][0].clone())
        .collect();
    let expected = origins.map(|origin| json!(format!("{origin}/services/callback")));
    assert_eq!(addresses, expected);
}

#[test]
fn what_a_service_must_have() {
    let one = OneService::with_own_app();
    one.fake.without(Part::Registration);
    one.enter("hub-7", None).unwrap();
    assert_eq!(client_of(&one.connect().unwrap()), "hub-7");
    assert!(one.fake.seen(Step::Register).is_empty());

    for part in [Part::Registration, Part::S256, Part::ResourceMetadata] {
        let one = OneService::jira();
        one.fake.without(part);
        assert_eq!(one.connect(), unsupported(), "{part:?}");
    }
    let one = OneService::jira();
    one.fake.answer_next(Step::Probe, Reply::Result(json!({})));
    assert_eq!(one.connect(), unsupported());
}

#[test]
fn the_metadata_may_be_where_openid_has_it() {
    let one = OneService::jira();
    let first = Reply::Result(one.fake.resource());
    for reply in [first.clone(), Reply::Status(404)] {
        one.fake.answer_next(Step::Metadata, reply);
    }
    one.connect().unwrap();

    for reply in [first, Reply::Status(404), Reply::Status(404)] {
        one.fake.answer_next(Step::Metadata, reply);
    }
    assert_eq!(one.connect(), unsupported());
}

#[test]
fn a_sign_in_that_fails() {
    let one = OneService::jira();
    let back = |returned| one.come_back_with(&one.connect().unwrap(), None, returned);
    let refused = |why: &str| Err(SignInError::Refused(why.to_string()));

    let cancelled = back(error("access_denied", Some("No.")));
    assert_eq!(cancelled, Err(SignInError::Cancelled));
    let explained = back(error("invalid_scope", Some("Ask your admin")));
    assert_eq!(explained, refused("Ask your admin"));
    assert_eq!(back(error("invalid_scope", None)), refused("invalid_scope"));

    let old = Reply::OAuthError("invalid_grant".to_string(), "The code is old.".to_string());
    one.fake.answer_next(Step::Exchange, old);
    let code = Returned::Code(Secret("x".to_string()));
    assert_eq!(back(code), refused("The code is old."));
    assert_eq!(one.count("service_sign_ins"), 0);
}

#[test]
fn a_forgotten_client_registers_again() {
    let one = OneService::jira();
    let url = one.connect().unwrap();
    one.fake.answer_next(Step::Exchange, no_client());
    assert_eq!(one.come_back(&url), Err(SignInError::Forgotten));
    assert_eq!(one.count("service_clients"), 0);
    one.connect().unwrap();
    assert_eq!(one.fake.seen(Step::Register).len(), 2);
}

#[test]
fn a_wrong_client_id() {
    let one = OneService::with_own_app();
    one.enter("wrong", None).unwrap();
    let url = one.connect().unwrap();
    one.fake.answer_next(Step::Exchange, no_client());
    assert_eq!(one.come_back(&url), Err(SignInError::UnknownClientId));
    assert_eq!(one.status().state, ServiceState::Off);
    assert_eq!(one.kept_app().unwrap().client_id, "wrong");

    one.enter("12.34", None).unwrap();
    one.sign_in();
    assert_eq!(one.status().state, ServiceState::Connected);
    assert!(one.fake.seen(Step::Register).is_empty());
}

#[test]
fn signing_in_with_the_own_client_id() {
    let one = OneService::with_own_app();
    one.enter("12.34", None).unwrap();
    for sign_ins in 1..=2 {
        let url = one.connect().unwrap();
        assert_eq!(client_of(&url), "12.34");
        one.come_back(&url).unwrap();
        let exchanges = one.fake.seen(Step::Exchange);
        assert_eq!(exchanges.len(), sign_ins);
        assert_eq!(exchanges[sign_ins - 1].body["client_id"], "12.34");
        assert_eq!(one.status().state, ServiceState::Connected);
        one.sign_out();
        assert_eq!(one.kept_app().unwrap().client_id, "12.34");
    }
    assert!(one.fake.seen(Step::Register).is_empty());
}

#[test]
fn an_attempt_nobody_came_back_from() {
    let one = OneService::jira();
    let first = client_of(&one.connect().unwrap());
    let url = one.connect().unwrap();
    let second = client_of(&url);
    assert_ne!(second, first);
    assert_eq!(one.fake.seen(Step::Register).len(), 2);
    assert_eq!(one.count("service_clients"), 1);
    one.come_back(&url).unwrap();

    let last = client_of(&one.connect().unwrap());
    assert_eq!(last, second);
    one.fake.answer_next(Step::Probe, Reply::Status(500));
    let failed = Err(SignInError::Unreachable(Reason::Status(500)));
    assert_eq!(one.connect(), failed);
    let url = one.connect().unwrap();
    assert_ne!(client_of(&url), last);
    assert_eq!(one.fake.seen(Step::Register).len(), 3);
    one.come_back(&url).unwrap();

    let old = client_of(&one.connect().unwrap());
    one.core.clock.advance(PENDING_SECS);
    assert_ne!(client_of(&one.connect().unwrap()), old);
}

#[test]
fn a_client_that_works_is_kept() {
    let one = OneService::jira();
    let url = one.connect().unwrap();
    let client = client_of(&url);
    one.come_back(&url).unwrap();
    for code in ["access_denied", "invalid_scope"] {
        let url = one.connect().unwrap();
        assert_eq!(client_of(&url), client, "before {code}");
        let failed = one.come_back_with(&url, None, error(code, None));
        assert!(failed.is_err(), "{code}");
    }
    assert_eq!(client_of(&one.connect().unwrap()), client);
    assert_eq!(one.fake.seen(Step::Register).len(), 1);

    let press_at = |origin: &str| client_of(&one.connect_from(origin).unwrap());
    let other = press_at("http://127.0.0.1");
    assert_ne!(other, client);
    assert_eq!(press_at(ORIGIN), client);
    assert_eq!(press_at("http://127.0.0.1"), other);
    assert_eq!(one.fake.seen(Step::Register).len(), 2);

    let one = OneService::with_own_app();
    one.enter("hub-7", None).unwrap();
    for _ in 0..2 {
        assert_eq!(client_of(&one.connect().unwrap()), "hub-7");
    }
    assert!(one.fake.seen(Step::Register).is_empty());
}

#[test]
fn leaving_does_not_lose_a_sign_in() {
    let one = OneService::jira();
    let url = one.connect().unwrap();
    let held = one.fake.hold(Step::Exchange);
    let services = one.services();
    let code = Returned::Code(Secret(one.fake.authorize(&url)));
    let (slot, pending) = services.returned(&state_of(&url), BROWSER).unwrap();
    let finish = async move { services.finish(&slot, pending, None, code).await };
    let browser = one.core.rt.spawn(finish);
    held.reached();
    browser.abort();
    let left = one.core.rt.block_on(browser).unwrap_err();
    assert!(left.is_cancelled());
    held.release();
    wait_until("the sign-in to be kept", || {
        one.kept_refresh_token() == Some(one.fake.newest_refresh_token())
    });
}

fn add_settings(one: &OneService) {
    let rows = format!(
        "INSERT INTO service_allowed VALUES ('local', 's1', '{0}', 'a'),
             ('local', 's1', 'x', 'a');
         INSERT INTO service_tools VALUES ('{0}', 'b', 'off');",
        one.slot().id
    );
    one.core.db().execute_batch(&rows).unwrap();
}

fn assert_only_settings_are_left(one: &OneService) {
    assert_eq!(one.count("service_sign_ins"), 0);
    assert_eq!(one.count("service_clients"), 0);
    let allowed = format!("service_allowed WHERE account_id = '{}'", one.slot().id);
    assert_eq!(one.count(&allowed), 0);
    assert_eq!(one.count("service_allowed WHERE account_id = 'x'"), 1);
    assert_eq!(one.count("service_tools"), 1);
}

#[test]
fn disconnecting() {
    let one = OneService::signed_in();
    add_settings(&one);
    let token = one.fake.newest_refresh_token();
    let held = one.fake.hold(Step::Revoke);
    one.sign_out();
    assert_only_settings_are_left(&one);
    held.reached();
    held.release();
    assert_eq!(one.fake.seen(Step::Revoke)[0].body["token"], token);
    one.sign_out();

    one.sign_in_and_list();
    assert_eq!(one.fake.seen(Step::Register).len(), 2);
    one.fake.answer_next(Step::Revoke, Reply::Status(500));
    one.sign_out();
    wait_until("the failure in the log", || {
        let line = "service jira: revoke: It answered with error 500.";
        one.log().contains(line)
    });
    assert_eq!(one.fake.seen(Step::Revoke).len(), 2);

    let one = OneService::jira();
    one.fake.without(Part::Revocation);
    one.sign_in_and_list();
    add_settings(&one);
    one.sign_out();
    assert_only_settings_are_left(&one);
    one.sign_in();
    assert!(one.fake.seen(Step::Revoke).is_empty());
}

#[test]
fn revoking_where_the_service_says() {
    let start = |has_own_url: bool| {
        OneService::start(|fake| Service {
            revoke_url: has_own_url.then(|| fake.own_revoke_url()),
            ..fake.service()
        })
    };
    let revoked = |one: &OneService| {
        one.sign_out();
        let revoked = || one.fake.seen(Step::Revoke);
        wait_until("the revocation", || !revoked().is_empty());
        let seen = revoked().remove(0);
        (seen.path, seen.body)
    };

    let one = start(true);
    one.fake.without(Part::Revocation);
    one.sign_in();
    let body = json!({ "token": one.fake.newest_access_token() });
    assert_eq!(revoked(&one), ("/own-revoke".to_string(), body));

    let one = start(true);
    one.sign_in();
    let (path, body) = revoked(&one);
    assert_eq!(path, "/revoke");
    assert_eq!(body["token"], one.fake.newest_refresh_token());

    let one = start(false);
    one.fake.without(Part::Revocation);
    one.sign_in();
    one.sign_out();
    one.sign_in();
    assert!(one.fake.seen(Step::Revoke).is_empty());
}

#[test]
fn a_sign_in_follows_no_redirect() {
    let one = OneService::jira();
    let redirect = |step| one.fake.answer_next(step, Reply::Redirect(307));
    let failed = SignInError::Unreachable(Reason::Redirect);

    redirect(Step::Probe);
    assert_eq!(one.connect(), Err(failed.clone()));
    redirect(Step::Metadata);
    assert_eq!(one.connect(), Err(failed.clone()));
    let resource = Reply::Result(one.fake.resource());
    one.fake.answer_next(Step::Metadata, resource);
    redirect(Step::Metadata);
    assert_eq!(one.connect(), Err(failed.clone()));
    redirect(Step::Register);
    assert_eq!(one.connect(), Err(failed.clone()));
    let url = one.connect().unwrap();
    redirect(Step::Exchange);
    assert_eq!(one.come_back(&url), Err(failed));

    one.sign_in();
    redirect(Step::Revoke);
    one.sign_out();
    wait_until("the failure in the log", || {
        let line = "service jira: revoke: It sent the Hub to another address.";
        one.log().contains(line)
    });
    assert_eq!(one.fake.elsewhere(), 0);
}

#[test]
fn a_callback_that_takes_too_long() {
    let one = OneService::jira();
    let limit = Duration::from_secs(1);
    let hooks = Hooks {
        callback_limit: Some(limit),
        ..Hooks::default()
    };
    one.in_paused_time(hooks, async |services| {
        let bus = services.0.bus.upgrade().unwrap();
        let slot = services.slots().remove(0);
        let browser = BROWSER.to_string();
        let url = services.connect(&slot, ORIGIN, browser).await.unwrap();
        let held = one.fake.hold(Step::Exchange);
        let code = Returned::Code(Secret(one.fake.authorize(&url)));
        let (_, pending) = services.returned(&state_of(&url), BROWSER).unwrap();
        let finish = {
            let (services, slot) = (services.clone(), slot.clone());
            async move { services.finish(&slot, pending, None, code).await }
        };
        let finish = tokio::spawn(finish);
        let held = reached(held).await;
        tokio::time::advance(limit).await;
        assert!(is_over(&finish).await);
        assert_eq!(finish.await.unwrap(), Err(SignInError::Slow));
        assert_eq!((slot.sign_in(), bus.seq()), (None, 0));
        let mut changed = services.changed();
        held.release();
        changed.changed().await.unwrap();
        assert!(slot.sign_in().unwrap().access_token.is_some());
    });
    let newest = one.fake.newest_refresh_token();
    assert_eq!(one.kept_refresh_token(), Some(newest));
}
