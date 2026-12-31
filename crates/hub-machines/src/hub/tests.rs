use std::sync::Arc;

use axum::body::Body;
use axum::http::header;
use hub_base::auth::{cookie_name, sha256_hex};
use hub_base::paths::PathRules;
use hub_base::stop::{StopReason, StopRequest};
use hub_base::testing::START;
use hub_base::web::layers;
use tokio::sync::watch;

use super::*;
use crate::machines::tests::{Harness, harness};
use crate::state::tests::{answer_of, browser, refused, state_with};
use crate::testing::FakeUpdater;

#[test]
fn a_stop_may_say_why() {
    for (body, reason) in [
        (r#"{"reason":"update"}"#, Some(StopReason::Update)),
        (r#"{"reason":"restart"}"#, Some(StopReason::Restart)),
        ("{}", None),
        (r#"{"reason":"x"}"#, None),
        ("not JSON", None),
        ("", None),
    ] {
        let (asked, _) = watch::channel(None);
        ask_to_stop(&asked, reason_of(body.as_bytes()));
        let first = Some(StopRequest { reason });
        assert_eq!(*asked.borrow(), first, "{body}");
        ask_to_stop(&asked, Some(StopReason::Restart));
        assert_eq!(*asked.borrow(), first, "{body}");
    }
}

#[test]
fn terminals_is_the_newest_feature_and_the_api_stays() {
    assert_eq!(FEATURES.last(), Some(&"terminals"));
    assert_eq!(API_VERSION, 2);
}

async fn state(updater: Arc<FakeUpdater>) -> (Harness, MachinesState) {
    let h = harness(Vec::new());
    let state = state_with(&h, updater).await;
    (h, state)
}

fn from_a_browser() -> Request {
    let mut request = Request::new(Body::from("{}"));
    request.extensions_mut().insert(browser().unwrap().0);
    request
}

fn token_required() -> (u16, Value) {
    let message = "This action is only available from the command line.";
    refused(403, "TOKEN_REQUIRED", message)
}

#[tokio::test]
async fn stop_with_a_cookie_is_refused_and_the_core_keeps_running() {
    let (_h, state) = state(Arc::default()).await;
    for request in [from_a_browser(), Request::new(Body::from("{}"))] {
        let answer = stop(State(state.clone()), request).await;
        assert_eq!(answer_of(answer).await, token_required());
        assert_eq!(*state.stop_requested.borrow(), None);
    }
}

#[tokio::test]
async fn a_cookie_is_refused_on_both_methods() {
    let updater: Arc<FakeUpdater> = Arc::default();
    let (_h, state) = state(updater.clone()).await;
    let posted = update(State(state.clone()), from_a_browser()).await;
    assert_eq!(answer_of(posted).await, token_required());
    let got = update_state(State(state.clone()), from_a_browser()).await;
    assert_eq!(answer_of(got).await, token_required());
    assert_eq!(updater.prepares(), 0);
}

#[tokio::test]
async fn stop_with_the_token_and_a_cookie_counts_as_the_token() {
    let (h, state) = state(Arc::default()).await;
    let (cookie, id_hash) = ("a-sign-in", sha256_hex("a-sign-in"));
    state.auth.locks.unlock(&id_hash, START);
    let insert = "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id)
                  VALUES (?1, ?2, ?2, 'd')";
    let signed_in = h.db.call(move |c| {
        hub_base::auth::set_password(c, "a test password").unwrap();
        c.execute(insert, rusqlite::params![id_hash, START + 86_400])
    });
    signed_in.await.unwrap();

    let router = routes().with_state(state.clone());
    let rules = PathRules::new(crate::rules());
    let app = layers(router, state.auth.clone(), rules, false, None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });

    let ask = async |with_token: bool| {
        let mut request = Request::post(format!("http://{to}{STOP_PATH}"))
            .header(header::HOST, format!("127.0.0.1:{}", state.auth.port))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, format!("{}={cookie}", cookie_name(0)));
        if with_token {
            let bearer = format!("Bearer {}", state.config.token);
            request = request.header(header::AUTHORIZATION, bearer);
        }
        let request = request.body(Body::from("{}")).unwrap();
        let answer = state.machines.http().request(request).await.unwrap();
        answer_of(answer.map(Body::new)).await
    };
    assert_eq!(ask(false).await, token_required());
    assert_eq!(ask(true).await, (202, json!({})));
}
