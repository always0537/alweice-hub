//! `POST` and `GET /api/hub/update`: this machine's own update, through a fake `Updater`.

#![cfg(feature = "testing")]

mod common;

use std::time::{Duration, Instant};

use common::{JSON, Resp, TestCore};
use hub_machines::self_update::{StartFailure, UpdateResult};
use serde_json::{Value, json};

const BUSY: &str = "Another install or uninstall is running. Try again when it finishes.";

fn post(c: &TestCore) -> Resp {
    let bearer = c.bearer();
    c.req(
        "POST",
        "/api/hub/update",
        &[("Authorization", &bearer), JSON],
        Some("{}"),
    )
}

fn get(c: &TestCore) -> Value {
    let bearer = c.bearer();
    let r = c.req(
        "GET",
        "/api/hub/update",
        &[("Authorization", &bearer)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// Asks `GET` until it says something other than `running`, for up to 5 seconds.
fn ended(c: &TestCore) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = get(c);
        if state != json!({"status":"running"}) {
            return state;
        }
        assert!(Instant::now() < deadline, "still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A core that has taken over the (empty) result of the core before it, so what the test sets
/// next is not read by that takeover.
fn started() -> TestCore {
    let c = common::start();
    assert_eq!(get(&c), Value::Null);
    c
}

fn signed_in(c: &TestCore) -> String {
    c.set_password(common::live::PASSWORD);
    common::sign_in(c)
}

#[test]
fn post_with_the_token_starts_the_update() {
    let c = started();
    c.updater.set_results(vec![Some(UpdateResult::Running)]);
    let r = post(&c);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"status":"running"}));
    assert_eq!(c.updater.starts(), 1);
    assert_eq!(get(&c), json!({"status":"running"}));
}

#[test]
fn a_cookie_is_refused_on_both_methods() {
    let c = started();
    let cookie = signed_in(&c);
    let r = c.req(
        "POST",
        "/api/hub/update",
        &[("Cookie", &cookie), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "TOKEN_REQUIRED");
    let r = c.req("GET", "/api/hub/update", &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "TOKEN_REQUIRED");
    assert_eq!(c.updater.starts(), 0);
}

#[test]
fn without_anything_the_usual_sign_in_rules_answer() {
    let c = started();
    let r = c.req("POST", "/api/hub/update", &[JSON], Some("{}"));
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "NO_PASSWORD");
    assert_eq!(c.get("/api/hub/update").code(), "NO_PASSWORD");
    c.set_password(common::live::PASSWORD);
    assert_eq!(
        c.req("POST", "/api/hub/update", &[JSON], Some("{}")).status,
        401
    );
    assert_eq!(c.get("/api/hub/update").status, 401);
    assert_eq!(c.updater.starts(), 0);
}

#[test]
fn a_second_post_while_running_is_refused() {
    let c = started();
    c.updater.set_results(vec![Some(UpdateResult::Running)]);
    assert_eq!(post(&c).status, 202);
    let r = post(&c);
    assert_eq!(r.status, 409);
    assert_eq!(r.code(), "UPDATE_RUNNING");
    assert_eq!(
        r.json()["error"]["message"],
        "An update is already running. Wait for it to finish."
    );
    assert_eq!(c.updater.starts(), 1);
}

#[test]
fn a_start_that_fails_says_why() {
    let c = started();
    c.updater.set_start(Some(StartFailure::Busy(BUSY.into())));
    let r = post(&c);
    assert_eq!(r.status, 409);
    assert_eq!(r.code(), "UPDATE_RUNNING");
    assert_eq!(r.json()["error"]["message"], BUSY);
    assert_eq!(get(&c), Value::Null);

    c.updater
        .set_start(Some(StartFailure::Other("boom".into())));
    let r = post(&c);
    assert_eq!(r.status, 424);
    assert_eq!(r.code(), "UPDATE_START_FAILED");
    assert_eq!(r.json()["error"]["message"], "boom");
    assert_eq!(get(&c), Value::Null);
}

#[test]
fn get_says_how_the_update_stands() {
    let c = started();
    assert_eq!(get(&c), Value::Null);
    let results = [
        (
            UpdateResult::Done {
                from: Some("0.8.0".into()),
                to: "0.9.0".into(),
            },
            json!({"status":"done","from":"0.8.0","to":"0.9.0"}),
        ),
        (
            UpdateResult::UpToDate {
                version: "0.9.0".into(),
            },
            json!({"status":"up_to_date","version":"0.9.0"}),
        ),
        (
            UpdateResult::failed("Could not check for a new version: offline"),
            json!({"status":"failed","step":null,
                   "message":"Could not check for a new version: offline",
                   "log":null,"kept":null,"rollbackFailed":false}),
        ),
    ];
    for (n, (result, shown)) in results.into_iter().enumerate() {
        c.updater
            .set_results(vec![Some(UpdateResult::Running), Some(result)]);
        assert_eq!(post(&c).status, 202);
        assert_eq!(get(&c), json!({"status":"running"}));
        assert_eq!(ended(&c), shown);
        // The fake forgets its results when the file is deleted, just after the result is out.
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.updater.clears() <= n {
            assert!(Instant::now() < deadline, "the result file was not deleted");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_restarted_core_answers_with_the_result_the_last_one_left() {
    let mut c = started();
    c.updater.set_results(vec![Some(UpdateResult::Done {
        from: Some("0.8.0".into()),
        to: "0.9.0".into(),
    })]);
    c.updater.set_result_delay(Duration::from_millis(500));
    c.restart();
    let done = json!({"status":"done","from":"0.8.0","to":"0.9.0"});
    assert_eq!(get(&c), done);
    assert_eq!(c.updater.clears(), 1);
    assert_eq!(get(&c), done);
}
