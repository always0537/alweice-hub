#![cfg(feature = "testing")]

//! Signing in to a service and out of it.

mod common;

use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;

use common::*;
use hub_base::config::ProxyOrigin;
use serde_json::json;

const UNSUPPORTED: &str = "This Hub can't sign in to Jira. Check for a newer Alweice Hub.";

fn unreachable(reason: &str) -> String {
    format!("Could not reach Jira: {reason} Try again in a few minutes.")
}

const ROUTES: [(&str, &str); 3] = [
    ("POST", "/api/services/jira/connect"),
    ("POST", "/api/services/callback"),
    ("DELETE", "/api/services/jira/sign-in"),
];

#[test]
fn only_a_browser_signed_in_here() {
    let (core, cookie, fake) = start_with_jira();
    for (method, path) in ROUTES {
        let r = core.req(method, path, &[JSON], Some("{}"));
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        // Also when another Hub says it asks for a browser.
        let bearer = core.bearer();
        let headers = [("Authorization", bearer.as_str()), JSON];
        for via in [&[][..], &[("x-alweice-via", "browser")]] {
            let r = core.req(method, path, &[&headers, via].concat(), Some("{}"));
            let message = "This is only for a signed-in browser.";
            assert_error(&r, 403, "BROWSER_ONLY", message);
        }
    }
    let r = browser(&core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path) in ROUTES {
        let r = browser(&core, &cookie, method, path, Some("{}"));
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
    assert!(fake.seen(Step::Probe).is_empty());
}

#[test]
fn connect_gives_the_sign_in_page() {
    let (core, cookie, fake) = start_with_jira();
    let url = page(&core, &cookie);
    let base = fake.service().url.replace("/mcp", "");
    assert!(url.starts_with(&format!("{base}/authorize?")), "{url}");
    let registered = &fake.seen(Step::Register)[0].body;
    let back = format!("{}/services/callback", origin(&core));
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
    let scope = coded(&fake.service().scopes.join("%20"));
    for (name, value) in [
        ("response_type", "code"),
        ("redirect_uri", &coded(&back)),
        ("scope", &scope),
        ("resource", &coded(&format!("{base}/mcp"))),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(query(&url, name), Some(value), "{name} in {url}");
    }
    assert!(query(&url, "client_id").unwrap().starts_with("client-"));
    for name in ["state", "code_challenge"] {
        // 32 bytes in base64url.
        assert_eq!(query(&url, name).unwrap().len(), 43, "{name} in {url}");
    }
}

#[test]
fn each_address_registers_once() {
    let fake = FakeService::start();
    let (mut core, _) = start(with(&[fake.service()]));
    core.proxy_origins = vec![ProxyOrigin::parse("https://hub.example").unwrap()];
    core.restart();
    let cookie = sign_in(&core);
    let origins = [
        format!("http://localhost:{}", core.port),
        format!("http://127.0.0.1:{}", core.port),
        "https://hub.example".to_string(),
    ];
    let press = |origin: &str| {
        let headers = [("Cookie", cookie.as_str()), ("Origin", origin), JSON];
        let r = core.req("POST", "/api/services/jira/connect", &headers, Some("{}"));
        assert_eq!(r.status, 200, "{}", r.body);
        let url = r.json()["url"].as_str().unwrap().to_string();
        query(&url, "client_id").unwrap().to_string()
    };
    let first: Vec<_> = origins.iter().map(|origin| press(origin)).collect();
    let second: Vec<_> = origins.iter().map(|origin| press(origin)).collect();
    assert_eq!(first, second);
    let registered = fake.seen(Step::Register);
    let addresses: Vec<_> = registered
        .iter()
        .map(|r| &r.body["redirect_uris"][0])
        .collect();
    let expected = origins.map(|origin| json!(format!("{origin}/services/callback")));
    assert_eq!(addresses, expected.iter().collect::<Vec<_>>());
}

#[test]
fn what_a_service_must_have() {
    let (core, cookie, fake) = start_with_own_app();
    set_client_id(&core, &cookie, "hub-7");
    let url = page(&core, &cookie);
    assert_eq!(query(&url, "client_id"), Some("hub-7"));
    assert!(fake.seen(Step::Register).is_empty());

    for part in [Part::Registration, Part::S256, Part::ResourceMetadata] {
        let (core, cookie, fake) = start_with_jira();
        fake.without(part);
        let r = connect(&core, &cookie);
        assert_error(&r, 409, "SERVICE_UNSUPPORTED", UNSUPPORTED);
    }
    let (core, cookie, fake) = start_with_jira();
    fake.answer_next(Step::Probe, Reply::Result(json!({})));
    let r = connect(&core, &cookie);
    assert_error(&r, 409, "SERVICE_UNSUPPORTED", UNSUPPORTED);
}

#[test]
fn the_metadata_may_be_where_openid_has_it() {
    let (core, cookie, fake) = start_with_jira();
    let first = Reply::Result(fake.resource());
    fake.answer_next(Step::Metadata, first.clone());
    fake.answer_next(Step::Metadata, Reply::Status(404));
    page(&core, &cookie);

    for reply in [first, Reply::Status(404), Reply::Status(404)] {
        fake.answer_next(Step::Metadata, reply);
    }
    let r = connect(&core, &cookie);
    assert_error(&r, 409, "SERVICE_UNSUPPORTED", UNSUPPORTED);
}

#[test]
fn connect_that_fails() {
    let (core, cookie, fake) = start_with_jira();
    fake.answer_next(Step::Probe, Reply::Status(403));
    let r = connect(&core, &cookie);
    let message = "Jira did not accept the sign-in: error 403. Try signing in again.";
    assert_error(&r, 424, "SERVICE_FAILED", message);

    let error_500 = unreachable("It answered with error 500.");
    fake.answer_next(Step::Probe, Reply::Status(500));
    let r = connect(&core, &cookie);
    assert_error(&r, 424, "SERVICE_FAILED", &error_500);

    fake.answer_next(Step::Metadata, Reply::Result(fake.resource()));
    fake.answer_next(Step::Metadata, Reply::Status(500));
    let r = connect(&core, &cookie);
    assert_error(&r, 424, "SERVICE_FAILED", &error_500);

    fake.close();
    wait_until("the service to be gone", || {
        TcpStream::connect(("127.0.0.1", fake.port())).is_err()
    });
    let r = connect(&core, &cookie);
    let message = unreachable("The connection failed.");
    assert_error(&r, 424, "SERVICE_FAILED", &message);

    let fake = FakeService::start();
    let (core, cookie) = start(Hooks {
        sign_in_limit: Some(Duration::from_secs(1)),
        ..with(&[fake.service()])
    });
    let _held = fake.hold(Step::Probe);
    let r = connect(&core, &cookie);
    let message = unreachable("It did not answer in time.");
    assert_error(&r, 424, "SERVICE_FAILED", &message);
}

#[test]
fn connect_that_is_refused() {
    let (core, cookie, fake) = start_with_jira();
    let headers = [("Cookie", cookie.as_str()), JSON];
    let r = core.req("POST", "/api/services/jira/connect", &headers, Some("{}"));
    let message = "Open the Hub in a browser to connect a service.";
    assert_error(&r, 400, "BAD_REQUEST", message);
    let r = browser(
        &core,
        &cookie,
        "POST",
        "/api/services/nope/connect",
        Some("{}"),
    );
    assert_error(&r, 404, "NOT_FOUND", "Not found.");
    assert!(fake.seen(Step::Probe).is_empty());
}

const OVER: &str = "This sign-in is over. Start it again.";

#[test]
fn signing_in_is_kept() {
    let (mut core, cookie, fake) = start_with_jira();
    let url = page(&core, &cookie);
    let r = come_back(&core, &cookie, &fake, &url);
    assert_eq!((r.status, r.json()), (200, json!({ "service": "jira" })));
    let form = &fake.seen(Step::Exchange)[0].body;
    assert_eq!(form["code_verifier"].as_str().unwrap().len(), 43);
    let back = format!("{}/services/callback", origin(&core));
    assert_eq!(form["redirect_uri"], back);
    assert_eq!(form["resource"], fake.service().url);

    core.restart_on_same_port();
    unlock(&core, &cookie);
    assert_eq!(kept_refresh_token(&core), Some(fake.newest_refresh_token()));
}

#[test]
fn a_sign_in_that_is_over() {
    let (mut core, cookie, fake) = start_with_jira();
    let over = |r: Resp| assert_error(&r, 409, "SIGN_IN_OVER", OVER);

    let url = page(&core, &cookie);
    let unknown = url.replace("state=", "state=x");
    over(come_back(&core, &cookie, &fake, &unknown));

    let other = sign_in(&core);
    over(come_back(&core, &other, &fake, &url));

    let newer = page(&core, &cookie);
    over(come_back(&core, &cookie, &fake, &url));

    core.clock.advance(15 * 60);
    unlock(&core, &cookie);
    over(come_back(&core, &cookie, &fake, &newer));

    let url = page(&core, &cookie);
    core.restart_on_same_port();
    unlock(&core, &cookie);
    over(come_back(&core, &cookie, &fake, &url));
    assert!(fake.seen(Step::Exchange).is_empty());

    let url = page(&core, &cookie);
    assert_eq!(come_back(&core, &cookie, &fake, &url).status, 200);
    over(come_back(&core, &cookie, &fake, &url));
    assert_eq!(fake.seen(Step::Exchange).len(), 1);
}

#[test]
fn a_sign_in_that_fails() {
    let (core, cookie, fake) = start_with_jira();
    let back = |fields| finish(&core, &cookie, &page(&core, &cookie), fields);

    let r = back(json!({ "error": "access_denied", "errorDescription": "No." }));
    let message = "You did not finish signing in. Try again when you are ready.";
    assert_error(&r, 409, "SIGN_IN_CANCELLED", message);

    let refused = |why| format!("Jira did not accept the sign-in: {why} Try signing in again.");
    let r = back(json!({ "error": "invalid_scope", "errorDescription": "Ask your admin" }));
    assert_error(&r, 424, "SERVICE_FAILED", &refused("Ask your admin."));
    let r = back(json!({ "error": "invalid_scope" }));
    assert_error(&r, 424, "SERVICE_FAILED", &refused("invalid_scope."));

    let reply = Reply::OAuthError("invalid_grant".to_string(), "The code is old.".to_string());
    fake.answer_next(Step::Exchange, reply);
    let r = back(json!({ "code": "x" }));
    assert_error(&r, 424, "SERVICE_FAILED", &refused("The code is old."));

    let r = back(json!({}));
    assert_error(&r, 400, "BAD_REQUEST", "\"code\" must be a string.");
    assert_eq!(count(&core, "service_sign_ins"), 0);
}

#[test]
fn a_forgotten_client_registers_again() {
    let reply = || Reply::OAuthError("invalid_client".to_string(), "Who?".to_string());
    let (core, cookie, fake) = start_with_jira();
    let url = page(&core, &cookie);
    fake.answer_next(Step::Exchange, reply());
    let r = come_back(&core, &cookie, &fake, &url);
    let message = "Jira no longer knows this Hub. Try signing in again.";
    assert_error(&r, 424, "SERVICE_FAILED", message);
    assert_eq!(count(&core, "service_clients"), 0);
    page(&core, &cookie);
    assert_eq!(fake.seen(Step::Register).len(), 2);

    let (core, cookie, fake) = start_with_own_app();
    set_client_id(&core, &cookie, "hub-7");
    let url = page(&core, &cookie);
    fake.answer_next(Step::Exchange, reply());
    let r = come_back(&core, &cookie, &fake, &url);
    assert_error(
        &r,
        424,
        "SERVICE_FAILED",
        "Jira does not know this Client ID.",
    );
    assert!(fake.seen(Step::Register).is_empty());
}

/// Who the Hub is at the service in the sign-in page at `url`.
fn client_of(url: &str) -> String {
    query(url, "client_id").unwrap().to_string()
}

#[test]
fn an_attempt_nobody_came_back_from() {
    let (core, cookie, fake) = start_with_jira();
    let first = client_of(&page(&core, &cookie));
    let url = page(&core, &cookie);
    let second = client_of(&url);
    assert_ne!(second, first);
    assert_eq!(fake.seen(Step::Register).len(), 2);
    assert_eq!(count(&core, "service_clients"), 1);
    assert_eq!(come_back(&core, &cookie, &fake, &url).status, 200);

    // The press that finds out may itself fail.
    let last = client_of(&page(&core, &cookie));
    assert_eq!(last, second);
    fake.answer_next(Step::Probe, Reply::Status(500));
    assert_eq!(connect(&core, &cookie).status, 424);
    let url = page(&core, &cookie);
    assert_ne!(client_of(&url), last);
    assert_eq!(fake.seen(Step::Register).len(), 3);
    assert_eq!(come_back(&core, &cookie, &fake, &url).status, 200);

    // Nor did the browser come back when it took too long.
    let old = client_of(&page(&core, &cookie));
    core.clock.advance(15 * 60);
    unlock(&core, &cookie);
    assert_ne!(client_of(&page(&core, &cookie)), old);
}

#[test]
fn a_client_that_works_is_kept() {
    let (core, cookie, fake) = start_with_jira();
    let url = page(&core, &cookie);
    let client = client_of(&url);
    assert_eq!(come_back(&core, &cookie, &fake, &url).status, 200);
    for (error, status) in [("access_denied", 409), ("invalid_scope", 424)] {
        let url = page(&core, &cookie);
        assert_eq!(client_of(&url), client, "before {error}");
        let r = finish(&core, &cookie, &url, json!({ "error": error }));
        assert_eq!(r.status, status, "{}", r.body);
    }
    assert_eq!(client_of(&page(&core, &cookie)), client);
    assert_eq!(fake.seen(Step::Register).len(), 1);

    // Nobody came back from that one, but it was for another address.
    let press_at = |host: &str| {
        let origin = format!("http://{host}:{}", core.port);
        let headers = [("Cookie", &*cookie), ("Origin", &*origin), JSON];
        let r = core.req("POST", "/api/services/jira/connect", &headers, Some("{}"));
        assert_eq!(r.status, 200, "{}", r.body);
        client_of(r.json()["url"].as_str().unwrap())
    };
    let other = press_at("localhost");
    assert_ne!(other, client);
    assert_eq!(press_at("127.0.0.1"), client);
    assert_eq!(press_at("localhost"), other);
    assert_eq!(fake.seen(Step::Register).len(), 2);

    let (core, cookie, fake) = start_with_own_app();
    set_client_id(&core, &cookie, "hub-7");
    for _ in 0..2 {
        assert_eq!(client_of(&page(&core, &cookie)), "hub-7");
    }
    assert!(fake.seen(Step::Register).is_empty());
}

#[test]
fn leaving_does_not_lose_a_sign_in() {
    let (core, cookie, fake) = start_with_jira();
    let url = page(&core, &cookie);
    let held = fake.hold(Step::Exchange);
    let body = json!({ "state": state_of(&url), "code": fake.authorize(&url) }).to_string();
    let mut browser = TcpStream::connect(("127.0.0.1", core.port)).unwrap();
    write!(
        browser,
        "POST /api/services/callback HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {cookie}\r\n\
         Origin: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        core.port,
        origin(&core),
        body.len()
    )
    .unwrap();
    held.reached();
    drop(browser);
    held.release();
    wait_until("the sign-in to be kept", || {
        kept_refresh_token(&core).is_some()
    });
}

#[test]
fn disconnecting() {
    let gone = |core: &TestCore| {
        assert_eq!(count(core, "service_sign_ins"), 0);
        assert_eq!(count(core, "service_clients"), 0);
        assert_eq!(settings(core), (vec!["x".to_string()], 1));
    };
    let (core, cookie, fake) = start_with_jira();
    fake.sign_in(&core, &cookie);
    add_settings(&core);
    let token = fake.newest_refresh_token();
    // It does not wait for the service.
    let held = fake.hold(Step::Revoke);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    gone(&core);
    held.reached();
    held.release();
    assert_eq!(fake.seen(Step::Revoke)[0].body["token"], token);
    assert_eq!(disconnect(&core, &cookie).status, 204);

    fake.sign_in(&core, &cookie);
    assert_eq!(fake.seen(Step::Register).len(), 2);
    fake.answer_next(Step::Revoke, Reply::Status(500));
    assert_eq!(disconnect(&core, &cookie).status, 204);
    wait_until("the failure in the log", || {
        core_log(&core).contains("service jira: revoke: It answered with error 500.")
    });
    // Neither did the one without a sign-in ask the service.
    assert_eq!(fake.seen(Step::Revoke).len(), 2);

    let (core, cookie, fake) = start_with_jira();
    fake.without(Part::Revocation);
    fake.sign_in(&core, &cookie);
    add_settings(&core);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    gone(&core);
    fake.sign_in(&core, &cookie);
    assert!(fake.seen(Step::Revoke).is_empty());
}

#[test]
fn revoking_where_the_service_says() {
    let start_with = |own_url: bool| {
        let fake = FakeService::start();
        let service = Service {
            revoke_url: own_url.then(|| fake.own_revoke_url()),
            ..fake.service()
        };
        let (core, cookie) = start(with(&[service]));
        (core, cookie, fake)
    };
    let revoked = |core: &TestCore, cookie: &str, fake: &FakeService| {
        assert_eq!(disconnect(core, cookie).status, 204);
        wait_until("the revocation", || !fake.seen(Step::Revoke).is_empty());
        let seen = fake.seen(Step::Revoke).remove(0);
        (seen.path, seen.body)
    };

    let (core, cookie, fake) = start_with(true);
    fake.without(Part::Revocation);
    fake.sign_in(&core, &cookie);
    let body = json!({ "token": fake.newest_access_token() });
    let expected = ("/own-revoke".to_string(), body);
    assert_eq!(revoked(&core, &cookie, &fake), expected);

    let (core, cookie, fake) = start_with(true);
    fake.sign_in(&core, &cookie);
    let (path, body) = revoked(&core, &cookie, &fake);
    assert_eq!(path, "/revoke");
    assert_eq!(body["token"], fake.newest_refresh_token());

    let (core, cookie, fake) = start_with(false);
    fake.without(Part::Revocation);
    fake.sign_in(&core, &cookie);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    fake.sign_in(&core, &cookie);
    assert!(fake.seen(Step::Revoke).is_empty());
}

#[test]
fn a_sign_in_follows_no_redirect() {
    let (core, cookie, fake) = start_with_jira();
    let message = unreachable("It sent the Hub to another address.");
    let failed = |r: Resp| assert_error(&r, 424, "SERVICE_FAILED", &message);
    let redirect = || Reply::Redirect(307);

    fake.answer_next(Step::Probe, redirect());
    failed(connect(&core, &cookie));
    fake.answer_next(Step::Metadata, redirect());
    failed(connect(&core, &cookie));
    fake.answer_next(Step::Metadata, Reply::Result(fake.resource()));
    fake.answer_next(Step::Metadata, redirect());
    failed(connect(&core, &cookie));
    fake.answer_next(Step::Register, redirect());
    failed(connect(&core, &cookie));
    let url = page(&core, &cookie);
    fake.answer_next(Step::Exchange, redirect());
    failed(come_back(&core, &cookie, &fake, &url));

    fake.sign_in(&core, &cookie);
    fake.answer_next(Step::Revoke, redirect());
    assert_eq!(disconnect(&core, &cookie).status, 204);
    wait_until("the failure in the log", || {
        core_log(&core).contains("service jira: revoke: It sent the Hub to another address.")
    });
    assert_eq!(fake.elsewhere(), 0);
}
