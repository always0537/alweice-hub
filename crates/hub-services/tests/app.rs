#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::json;

const HINT: &str = "In the settings of your app.";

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
    let app = path(&core, &cookie, "app");
    let r = browser(&core, &cookie, "PUT", &app, Some(&entered));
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
    assert_eq!(
        all.json()["services"][0]["accounts"][0]["app"]["hasSecret"],
        true
    );
    assert_eq!(note(all), 200);
    said += &core_log(&core);
    assert!(!said.contains(SECRET), "{said}");
}
