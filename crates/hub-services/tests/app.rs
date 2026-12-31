#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::{Value, json};

const HINT: &str = "In the settings of your app.";

fn app(core: &TestCore, cookie: &str) -> Value {
    services(core, cookie)["services"][0]["app"].clone()
}

fn has(client_id: &str) -> Value {
    json!({ "hint": HINT, "clientId": client_id, "hasSecret": null })
}

#[test]
fn the_client_id_is_kept() {
    let (mut core, cookie, _fake) = start_with_own_app();
    let none = json!({ "hint": HINT, "clientId": null, "hasSecret": null });
    assert_eq!(app(&core, &cookie), none);
    let before = events(&core, &cookie);

    let r = put_client_id(&core, &cookie, "12.34");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), services(&core, &cookie)["services"][0]);
    assert_eq!(r.json()["app"], has("12.34"));
    assert_eq!(events(&core, &cookie), before + 1);

    set_client_id(&core, &cookie, " \t56.78\n");
    assert_eq!(app(&core, &cookie), has("56.78"));
    assert_eq!(events(&core, &cookie), before + 2);

    core.restart_on_same_port();
    unlock(&core, &cookie);
    assert_eq!(app(&core, &cookie), has("56.78"));
}

#[test]
fn what_is_not_taken() {
    let (core, cookie, fake) = start_with_own_app();
    let longest = "a".repeat(200);
    set_client_id(&core, &cookie, &longest);
    let before = events(&core, &cookie);
    let too_long = "a".repeat(201);
    let message = "The Client ID must be 1 to 200 letters, digits or symbols, without spaces.";
    for client_id in [
        "",
        " \n",
        &too_long,
        "12 34",
        "12\t34",
        "12.34中文",
        "12\u{7f}34",
    ] {
        let r = put_client_id(&core, &cookie, client_id);
        assert_error(&r, 400, "BAD_REQUEST", message);
    }
    let r = browser(&core, &cookie, "PUT", APP, Some("{}"));
    assert_error(&r, 400, "BAD_REQUEST", "\"clientId\" must be a string.");
    let body = Some(r#"{"clientId":"12.34"}"#);
    let r = browser(&core, &cookie, "PUT", "/api/services/nope/app", body);
    assert_error(&r, 404, "NOT_FOUND", "Not found.");

    fake.sign_in(&core, &cookie);
    let r = put_client_id(&core, &cookie, "12.34");
    assert_error(&r, 409, "CONFLICT", "Disconnect Jira first.");
    assert_eq!(app(&core, &cookie), has(&longest));
    assert_eq!(events(&core, &cookie), before + 2);

    end_sign_in(&core, &fake);
    set_client_id(&core, &cookie, "12.34");
    assert_eq!(app(&core, &cookie), has("12.34"));

    let (core, cookie, _fake) = start_with_jira();
    let r = put_client_id(&core, &cookie, "12.34");
    assert_error(&r, 404, "NOT_FOUND", "Not found.");
    assert_eq!(app(&core, &cookie), Value::Null);
}

#[test]
fn the_client_secret_is_never_told() {
    const SECRET: &str = "fake-secret-1";
    let fake = FakeService::start();
    let (core, cookie) = start(with(&[Service {
        app_hint: Some(HINT.to_string()),
        app_secret: true,
        ..fake.service()
    }]));
    let mut said = String::new();
    let mut note = |r: Resp| {
        said += &format!("{:?} {}\n", r.headers, r.body);
        r.status
    };
    let entered = json!({ "clientId": "12.34", "clientSecret": SECRET }).to_string();
    let r = browser(&core, &cookie, "PUT", APP, Some(&entered));
    assert_eq!(note(r), 200);
    let url = page(&core, &cookie);
    fake.answer_next(Step::Exchange, Reply::Status(500));
    assert_eq!(note(come_back(&core, &cookie, &fake, &url)), 424);
    fake.sign_in(&core, &cookie);
    fake.expire();
    fake.answer_next(Step::Renew, Reply::Status(500));
    call(&core, "x", json!({})).unwrap_err();
    call(&core, "x", json!({})).unwrap();
    for step in [Step::Exchange, Step::Renew] {
        assert_eq!(
            fake.seen(step).last().unwrap().body["client_secret"],
            SECRET
        );
    }
    fake.answer_next(Step::Revoke, Reply::Status(500));
    assert_eq!(note(disconnect(&core, &cookie)), 204);
    wait_until("the failure in the log", || {
        core_log(&core).contains("service jira: revoke")
    });
    assert!(events(&core, &cookie) > 0);
    let all = browser(&core, &cookie, "GET", SERVICES, None);
    assert_eq!(all.json()["services"][0]["app"]["hasSecret"], true);
    assert_eq!(note(all), 200);
    said += &core_log(&core);
    assert!(!said.contains(SECRET), "{said}");
}

#[test]
fn connect_needs_it() {
    let (core, cookie, fake) = start_with_own_app();
    let r = connect(&core, &cookie);
    assert_error(&r, 409, "CONFLICT", "Enter the Client ID first.");
    assert!(fake.seen(Step::Probe).is_empty());
}

#[test]
fn signing_in_with_it() {
    let (core, cookie, fake) = start_with_own_app();
    set_client_id(&core, &cookie, "12.34");
    for sign_ins in 1..=2 {
        assert_eq!(query(&page(&core, &cookie), "client_id"), Some("12.34"));
        fake.sign_in(&core, &cookie);
        let exchanges = fake.seen(Step::Exchange);
        assert_eq!(exchanges.len(), sign_ins);
        assert_eq!(exchanges[sign_ins - 1].body["client_id"], "12.34");
        assert_eq!(status(&core).state, ServiceState::Connected);
        assert_eq!(disconnect(&core, &cookie).status, 204);
        assert_eq!(app(&core, &cookie), has("12.34"));
    }
    assert!(fake.seen(Step::Register).is_empty());
}

#[test]
fn a_wrong_client_id() {
    let (core, cookie, fake) = start_with_own_app();
    set_client_id(&core, &cookie, "wrong");
    let url = page(&core, &cookie);
    let reply = Reply::OAuthError("invalid_client".to_string(), "Who?".to_string());
    fake.answer_next(Step::Exchange, reply);
    let r = come_back(&core, &cookie, &fake, &url);
    let message = "Jira does not know this Client ID.";
    assert_error(&r, 424, "SERVICE_FAILED", message);
    assert_eq!(status(&core).state, ServiceState::Off);
    assert_eq!(app(&core, &cookie), has("wrong"));

    set_client_id(&core, &cookie, "12.34");
    fake.sign_in(&core, &cookie);
    assert_eq!(status(&core).state, ServiceState::Connected);
    assert!(fake.seen(Step::Register).is_empty());
}
