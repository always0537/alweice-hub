#![cfg(feature = "testing")]

//! Renewing a sign-in, and stopping while that is under way.

mod common;

use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use common::*;
use hub_services::Reason;
use serde_json::json;
use tokio::time::timeout;

const DAY: i64 = 24 * 60 * 60;

/// Signed in, with these hooks but one service.
fn signed_in(hooks: Hooks) -> (TestCore, String, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(Hooks {
        services: Some(vec![fake.service()]),
        ..hooks
    });
    fake.sign_in(&core, &cookie);
    (core, cookie, fake)
}

fn oauth_error(code: &str) -> Reply {
    Reply::OAuthError(code.to_string(), "No.".to_string())
}

fn renewals(fake: &FakeService) -> usize {
    fake.seen(Step::Renew).len()
}

#[test]
fn it_is_renewed_in_time() {
    let (core, _, fake) = signed_in(Hooks::default());
    let first = fake.newest_refresh_token();
    // Just enough time left.
    core.clock.advance(3600 - 5 * 60);
    call(&core, "x", json!({})).unwrap();
    assert_eq!(renewals(&fake), 0);
    core.clock.advance(1);
    call(&core, "x", json!({})).unwrap();
    assert_eq!(renewals(&fake), 1);
    let form = &fake.seen(Step::Renew)[0].body;
    assert_eq!(form["refresh_token"], first);
    assert_eq!(form["resource"], fake.service().url);
    assert!(form.get("client_secret").is_none());
    let second = fake.newest_refresh_token();
    assert_eq!(kept_refresh_token(&core), Some(second.clone()));

    fake.expire();
    // The refused one and the same again.
    let held = fake.hold(Step::Renew);
    let calls = fake.calls().len();
    let waiting = call_apart(&core);
    held.reached();
    assert_eq!(kept_refresh_token(&core), Some(second));
    held.release();
    core.rt.block_on(waiting).unwrap().unwrap();
    assert_eq!(kept_refresh_token(&core), Some(fake.newest_refresh_token()));
    assert_eq!((renewals(&fake), fake.calls().len()), (2, calls + 2));
}

/// Some services give no new refresh token.
#[test]
fn an_old_refresh_token_stays_without_a_new_one() {
    let (core, _, fake) = signed_in(Hooks::default());
    let first = fake.newest_refresh_token();
    let tokens = json!({ "access_token": "a", "expires_in": 3600 });
    fake.answer_next(Step::Renew, Reply::Result(tokens));
    fake.answer_next(Step::Call, Reply::Status(401));
    // The fake does not know this access token, so the call itself is refused.
    assert_eq!(call(&core, "x", json!({})), Err(ServiceError::SignInAgain));
    assert_eq!(fake.seen(Step::Renew)[0].body["refresh_token"], first);
    assert_eq!(renewals(&fake), 1);
}

#[test]
fn renewed_once_for_all() {
    let (core, _, fake) = signed_in(Hooks::default());
    call(&core, "x", json!({})).unwrap();
    // All are there before the first is refused.
    let held: Vec<_> = (0..10).map(|_| fake.hold(Step::Call)).collect();
    let calls: Vec<_> = (0..10).map(|_| call_apart(&core)).collect();
    held.iter().for_each(Held::reached);
    fake.expire();
    drop(held);
    for call in calls {
        core.rt.block_on(call).unwrap().unwrap();
    }
    assert_eq!((renewals(&fake), fake.calls().len()), (1, 21));
}

#[test]
fn a_sign_in_that_no_longer_works() {
    let ended = "Your sign-in to Jira has ended. You have to sign in once more. Your tool settings \
                 are kept.";
    let refused = "Jira does not accept this sign-in any more. You have to sign in once more. Your \
                   tool settings are kept.";
    for (step, reply, problem, clients) in [
        (Step::Renew, oauth_error("invalid_grant"), ended, 1),
        (Step::Renew, oauth_error("invalid_client"), ended, 0),
        // The new one is refused too.
        (Step::Call, Reply::Status(401), refused, 1),
    ] {
        let (mut core, cookie, fake) = signed_in(Hooks::default());
        call(&core, "x", json!({})).unwrap();
        fake.expire();
        if step == Step::Call {
            fake.answer_next(step, reply.clone());
        }
        fake.answer_next(step, reply);
        assert_eq!(call(&core, "x", json!({})), Err(ServiceError::SignInAgain));
        assert_eq!(count(&core, "service_clients"), clients, "{problem}");
        let seen = [Step::Initialize, Step::Call, Step::Renew, Step::Probe];
        let requests = || seen.map(|step| fake.seen(step).len());
        let before = requests();
        core.restart_on_same_port();
        let now = status(&core);
        assert_eq!(now.state, ServiceState::SignInAgain);
        assert_eq!(now.problem.as_deref(), Some(problem));
        assert_eq!(call(&core, "x", json!({})), Err(ServiceError::SignInAgain));
        assert_eq!(requests(), before);

        unlock(&core, &cookie);
        fake.sign_in(&core, &cookie);
        assert_eq!(status(&core).state, ServiceState::Connected);
        assert_eq!(status(&core).problem, None);
        assert_eq!(fake.seen(Step::Register).len(), 2 - clients as usize);
        call(&core, "x", json!({})).unwrap();
    }
}

#[test]
fn another_word_for_an_ended_sign_in() {
    let error = |code: &str| Reply::Result(json!({ "ok": false, "error": code }));
    let (core, _, fake) = signed_in(Hooks::default());
    fake.expire();
    fake.answer_next(Step::Renew, error("ratelimited"));
    let refused = Err(ServiceError::Refused("ratelimited".to_string()));
    assert_eq!(call(&core, "x", json!({})), refused);
    assert_eq!(status(&core).state, ServiceState::Connected);
    assert_eq!(kept_refresh_token(&core), Some(fake.newest_refresh_token()));

    fake.answer_next(Step::Renew, error("invalid_refresh_token"));
    assert_eq!(call(&core, "x", json!({})), Err(ServiceError::SignInAgain));
    assert_eq!(status(&core).state, ServiceState::SignInAgain);
    assert_eq!(kept_refresh_token(&core), None);
}

#[test]
fn a_renewal_that_could_not_be_made() {
    let (core, _, fake) = signed_in(Hooks::default());
    for (reply, reason) in [
        (Reply::Drop, Reason::Failed),
        (Reply::Status(500), Reason::Status(500)),
        (Reply::Redirect(307), Reason::Redirect),
    ] {
        fake.expire();
        fake.answer_next(Step::Renew, reply);
        let unreachable = Err(ServiceError::Unreachable(reason));
        assert_eq!(call(&core, "x", json!({})), unreachable);
        assert_eq!(status(&core).state, ServiceState::Connected);
        assert_eq!(status(&core).problem, None);
        call(&core, "x", json!({})).unwrap();
    }
    assert_eq!(fake.elsewhere(), 0);
}

#[test]
fn leaving_does_not_lose_a_renewal() {
    let (core, _, fake) = signed_in(Hooks::default());
    let first = fake.newest_refresh_token();
    fake.expire();
    let held = fake.hold(Step::Renew);
    let agent = call_apart(&core);
    held.reached();
    agent.abort();
    assert!(core.rt.block_on(agent).unwrap_err().is_cancelled());
    held.release();
    wait_until("the new tokens to be kept", || {
        kept_refresh_token(&core).is_some_and(|token| token != first)
    });
    call(&core, "x", json!({})).unwrap();
    assert_eq!(renewals(&fake), 1);
}

#[test]
fn disconnecting_during_a_renewal() {
    let (core, cookie, fake) = signed_in(Hooks::default());
    call(&core, "x", json!({})).unwrap();
    let calls = fake.calls().len();
    core.clock.advance(3600);
    unlock(&core, &cookie);
    let held = fake.hold(Step::Renew);
    let waiting = call_apart(&core);
    held.reached();
    std::thread::scope(|scope| {
        let disconnected = scope.spawn(|| disconnect(&core, &cookie));
        // Once nothing new is done with the sign-in, the request to sign out is there. Before that
        // a call waits for the renewal too.
        wait_until("the user to leave", || {
            let call = core.state().services.call("jira", "x", json!({}));
            let answer = async { timeout(Duration::from_millis(50), call).await };
            core.rt.block_on(answer) == Ok(Err(ServiceError::NotConnected))
        });
        assert!(!disconnected.is_finished());
        assert!(kept_refresh_token(&core).is_some());
        held.release();
        assert_eq!(disconnected.join().unwrap().status, 204);
    });
    assert_eq!(count(&core, "service_sign_ins"), 0);
    let answer = core.rt.block_on(waiting).unwrap();
    assert_eq!(answer, Err(ServiceError::NotConnected));
    assert_eq!(fake.calls().len(), calls);
    wait_until("the revocation", || !fake.seen(Step::Revoke).is_empty());
    let revoked = &fake.seen(Step::Revoke)[0].body["token"];
    assert_eq!(*revoked, fake.newest_refresh_token());
}

#[test]
fn renewed_every_day() {
    let (fake, other) = (FakeService::start(), FakeService::start());
    let off = Service {
        id: "off".to_string(),
        ..other.service()
    };
    let (core, cookie) = start(Hooks {
        tick: Some(Duration::from_millis(20)),
        ..with(&[fake.service(), off])
    });
    fake.sign_in(&core, &cookie);
    core.clock.advance(DAY - 1);
    for day in 1..=2 {
        assert_eq!(renewals(&fake), day - 1);
        core.clock.advance(if day == 1 { 1 } else { DAY });
        // One more would have come before the next day's.
        wait_until("the renewal", || {
            kept_refresh_token(&core) == Some(fake.newest_refresh_token()) && renewals(&fake) == day
        });
    }
    assert!(other.seen(Step::Probe).is_empty());
}

#[test]
fn stopping_waits_for_a_renewal() {
    let (core, _, fake) = signed_in(Hooks::default());
    fake.expire();
    let held = fake.hold(Step::Renew);
    let _waiting = call_apart(&core);
    held.reached();
    let services = core.state().services.clone();
    core.rt.block_on(async {
        let mut stopped = pin!(services.stop());
        let first = stopped
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        assert_eq!(first, Poll::Pending);
        held.release();
        stopped.await;
    });
    assert_eq!(kept_refresh_token(&core), Some(fake.newest_refresh_token()));
}

#[test]
fn stopping_does_not_wait_for_ever() {
    let (core, _, fake) = signed_in(Hooks {
        stop_wait: Some(Duration::from_millis(50)),
        ..Hooks::default()
    });
    let started = Instant::now();
    let call_held = fake.hold(Step::Call);
    let _call = call_apart(&core);
    call_held.reached();
    fake.expire();
    let renewal_held = fake.hold(Step::Renew);
    let _renewal = call_apart(&core);
    renewal_held.reached();
    core.rt.block_on(core.state().services.stop());
    drop(core);
    // Waiting for either request would take 30 seconds or more.
    assert!(started.elapsed() < Duration::from_secs(25));
}

/// Its body says nothing of the request, and may never end.
#[test]
fn a_refused_sign_in_in_an_event_stream_is_renewed() {
    let (core, _, fake) = signed_in(Hooks::default());
    for (at, open) in [false, true].into_iter().enumerate() {
        let calls = fake.calls().len();
        fake.answer_next(Step::Call, Reply::EventStream { status: 401, open });
        call(&core, "x", json!({})).unwrap();
        assert_eq!(renewals(&fake), at + 1, "open {open}");
        assert_eq!(fake.calls().len(), calls + 2, "open {open}");
    }
}
