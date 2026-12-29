#![cfg(feature = "testing")]

//! Signing in to a service and out of it.

mod common;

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
            "client_name": "Alweice Hub",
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
    let fake = FakeService::start();
    let service = Service {
        client_id: Some("hub-7".to_string()),
        ..fake.service()
    };
    let (core, cookie) = start(with(&[service]));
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
        std::net::TcpStream::connect(("127.0.0.1", fake.port())).is_err()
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
