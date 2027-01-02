use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use hub_base::testing::wait_until;
use serde_json::json;

use crate::Hooks;
use crate::errors::{Reason, ServiceError};
use crate::service::Service;
use crate::status::ServiceState;
use crate::testing::one_service::{CLIENT_SECRET, OneService, invalid_grant};
use crate::testing::{FakeService, Held, Reply, Step};

use super::RENEW_SECS;

#[test]
fn renewing_with_the_secret() {
    let one = OneService::with_app_secret();
    one.enter("12.34", Some(CLIENT_SECRET)).unwrap();
    one.sign_in();
    one.fake.expire();
    let services = one.services();
    let account = one.slot().id.clone();
    let call = services.call(&account, "x", json!({}));
    one.core.rt.block_on(call).unwrap();
    let form = &one.fake.seen(Step::Renew)[0].body;
    assert_eq!(form["client_id"], "12.34");
    assert_eq!(form["client_secret"], CLIENT_SECRET);
}

#[test]
fn other_words_for_an_ended_sign_in() {
    for code in ["bad_refresh_token", "incorrect_client_credentials"] {
        let one = OneService::with_app_secret();
        one.enter("12.34", Some(CLIENT_SECRET)).unwrap();
        one.sign_in();
        one.fake.expire();
        let reply = Reply::Result(json!({ "error": code }));
        one.fake.answer_next(Step::Renew, reply);
        let services = one.services();
        let account = one.slot().id.clone();
        let call = services.call(&account, "x", json!({}));
        let answer = one.core.rt.block_on(call);
        assert_eq!(answer, Err(ServiceError::SignInAgain), "{code}");
        assert_eq!(services.status()[0].state, ServiceState::SignInAgain);
        assert_eq!(one.slot().sign_in().unwrap().refresh_token, None);
    }
}

fn renewals(one: &OneService) -> usize {
    one.fake.seen(Step::Renew).len()
}

#[test]
fn it_is_renewed_in_time() {
    let one = OneService::signed_in();
    let first = one.fake.newest_refresh_token();
    one.core.clock.advance(3600 - 5 * 60);
    one.call().unwrap();
    assert_eq!(renewals(&one), 0);
    one.core.clock.advance(1);
    one.call().unwrap();
    assert_eq!(renewals(&one), 1);
    let form = &one.fake.seen(Step::Renew)[0].body;
    assert_eq!(form["refresh_token"], first);
    assert_eq!(form["resource"], one.fake.service().url);
    assert!(form.get("client_secret").is_none());
    let second = one.fake.newest_refresh_token();
    assert_eq!(one.kept_refresh_token(), Some(second.clone()));

    one.fake.expire();
    let held = one.fake.hold(Step::Renew);
    let calls = one.fake.calls().len();
    let waiting = one.call_apart();
    held.reached();
    assert_eq!(one.kept_refresh_token(), Some(second));
    held.release();
    one.core.rt.block_on(waiting).unwrap().unwrap();
    let third = one.fake.newest_refresh_token();
    assert_eq!(one.kept_refresh_token(), Some(third));
    assert_eq!((renewals(&one), one.fake.calls().len()), (2, calls + 2));
}

/// Some services give no new refresh token.
#[test]
fn an_old_refresh_token_stays_without_a_new_one() {
    let one = OneService::signed_in();
    let first = one.fake.newest_refresh_token();
    let tokens = json!({ "access_token": "a", "expires_in": 3600 });
    one.fake.answer_next(Step::Renew, Reply::Result(tokens));
    one.fake.answer_next(Step::Call, Reply::Status(401));
    let [refused, again] = [Step::Call; 2].map(|step| one.fake.hold(step));
    let waiting = one.call_apart();
    refused.release();
    again.reached();
    assert_eq!(one.kept_refresh_token(), Some(first.clone()));
    again.release();
    let answer = one.core.rt.block_on(waiting).unwrap();
    assert_eq!(answer, Err(ServiceError::SignInAgain));
    assert_eq!(one.fake.seen(Step::Renew)[0].body["refresh_token"], first);
    assert_eq!(renewals(&one), 1);
}

#[test]
fn renewed_once_for_all() {
    let one = OneService::signed_in();
    one.call().unwrap();
    let held: Vec<_> = (0..10).map(|_| one.fake.hold(Step::Call)).collect();
    let calls: Vec<_> = (0..10).map(|_| one.call_apart()).collect();
    held.iter().for_each(Held::reached);
    one.fake.expire();
    drop(held);
    for call in calls {
        one.core.rt.block_on(call).unwrap().unwrap();
    }
    assert_eq!((renewals(&one), one.fake.calls().len()), (1, 21));
}

#[test]
fn a_sign_in_that_no_longer_works() {
    let ended = "Your sign-in to Jira has ended. You have to sign in once more. Your tool settings \
                 are kept.";
    let refused = "Jira does not accept this sign-in any more. You have to sign in once more. Your \
                   tool settings are kept.";
    let no_client = Reply::OAuthError("invalid_client".to_string(), "No.".to_string());
    for (step, reply, problem, clients) in [
        (Step::Renew, invalid_grant(), ended, 1),
        (Step::Renew, no_client, ended, 0),
        (Step::Call, Reply::Status(401), refused, 1),
    ] {
        let mut one = OneService::signed_in();
        one.call().unwrap();
        one.fake.expire();
        if step == Step::Call {
            one.fake.answer_next(step, reply.clone());
        }
        one.fake.answer_next(step, reply);
        assert_eq!(one.call(), Err(ServiceError::SignInAgain));
        assert_eq!(one.count("service_clients"), clients, "{problem}");
        let seen = [Step::Initialize, Step::Call, Step::Renew, Step::Probe];
        let requests = |one: &OneService| seen.map(|step| one.fake.seen(step).len());
        let before = requests(&one);
        one.core.restart();
        let now = one.status();
        assert_eq!(now.state, ServiceState::SignInAgain);
        assert_eq!(now.problem.as_deref(), Some(problem));
        assert_eq!(one.call(), Err(ServiceError::SignInAgain));
        assert_eq!(requests(&one), before);

        one.sign_in_and_list();
        let now = one.status();
        assert_eq!((now.state, now.problem), (ServiceState::Connected, None));
        let registered = one.fake.seen(Step::Register).len();
        assert_eq!(registered, 2 - clients as usize);
        one.call().unwrap();
    }
}

#[test]
fn another_word_for_an_ended_sign_in() {
    let error = |code: &str| Reply::Result(json!({ "ok": false, "error": code }));
    let one = OneService::signed_in();
    one.fake.expire();
    one.fake.answer_next(Step::Renew, error("ratelimited"));
    let refused = Err(ServiceError::Refused {
        status: None,
        said: "ratelimited".to_string(),
    });
    assert_eq!(one.call(), refused);
    assert_eq!(one.status().state, ServiceState::Connected);
    let newest = one.fake.newest_refresh_token();
    assert_eq!(one.kept_refresh_token(), Some(newest));

    let reply = error("invalid_refresh_token");
    one.fake.answer_next(Step::Renew, reply);
    assert_eq!(one.call(), Err(ServiceError::SignInAgain));
    assert_eq!(one.status().state, ServiceState::SignInAgain);
    assert_eq!(one.kept_refresh_token(), None);
}

#[test]
fn a_renewal_that_could_not_be_made() {
    let one = OneService::signed_in();
    for (reply, reason) in [
        (Reply::Drop, Reason::Failed),
        (Reply::Status(500), Reason::Status(500)),
        (Reply::Redirect(307), Reason::Redirect),
    ] {
        one.fake.expire();
        one.fake.answer_next(Step::Renew, reply);
        assert_eq!(one.call(), Err(ServiceError::Unreachable(reason)));
        let now = one.status();
        assert_eq!((now.state, now.problem), (ServiceState::Connected, None));
        one.call().unwrap();
    }
    assert_eq!(one.fake.elsewhere(), 0);
}

#[test]
fn leaving_does_not_lose_a_renewal() {
    let one = OneService::signed_in();
    let first = one.fake.newest_refresh_token();
    one.fake.expire();
    let held = one.fake.hold(Step::Renew);
    let agent = one.call_apart();
    held.reached();
    agent.abort();
    let left = one.core.rt.block_on(agent).unwrap_err();
    assert!(left.is_cancelled());
    held.release();
    wait_until("the new tokens to be kept", || {
        one.kept_refresh_token().is_some_and(|token| token != first)
    });
    one.call().unwrap();
    assert_eq!(renewals(&one), 1);
}

#[test]
fn disconnecting_during_a_renewal() {
    let one = OneService::signed_in();
    one.call().unwrap();
    let calls = one.fake.calls().len();
    one.core.clock.advance(3600);
    let held = one.fake.hold(Step::Renew);
    let waiting = one.call_apart();
    held.reached();
    let (services, slot) = (one.services(), one.slot());
    let sign_out = async move { services.sign_out(&slot).await };
    let signed_out = one.core.rt.spawn(sign_out);
    let slot = one.slot();
    let leaving = || slot.leaving.load(super::Ordering::SeqCst);
    wait_until("the user to leave", || leaving() > 0);
    assert_eq!(one.call(), Err(ServiceError::NotConnected));
    assert!(!signed_out.is_finished());
    assert!(one.kept_refresh_token().is_some());
    held.release();
    one.core.rt.block_on(signed_out).unwrap().unwrap();

    assert_eq!(one.count("service_sign_ins"), 0);
    let answer = one.core.rt.block_on(waiting).unwrap();
    assert_eq!(answer, Err(ServiceError::NotConnected));
    assert_eq!(one.fake.calls().len(), calls);
    let revoked = || one.fake.seen(Step::Revoke);
    wait_until("the revocation", || !revoked().is_empty());
    let token = &revoked()[0].body["token"];
    assert_eq!(*token, one.fake.newest_refresh_token());
}

#[test]
fn a_renewal_is_due_after_a_day() {
    let one = OneService::signed_in();
    let sign_in = one.slot().sign_in().unwrap();
    let renewed_at = sign_in.renewed_at.unwrap();
    assert!(!sign_in.is_due(renewed_at + RENEW_SECS - 1));
    assert!(sign_in.is_due(renewed_at + RENEW_SECS));
    let without_a_token = super::SignIn {
        refresh_token: None,
        ..sign_in
    };
    assert!(!without_a_token.is_due(renewed_at + RENEW_SECS));
}

#[test]
fn renewed_every_day() {
    let other = FakeService::start();
    let off = Service {
        id: "off".to_string(),
        ..other.service()
    };
    let hooks = Hooks {
        tick: Some(Duration::from_millis(20)),
        ..Hooks::default()
    };
    let one = OneService::start_with(hooks, vec![off], FakeService::service);
    one.sign_in_and_list();
    one.core.clock.advance(RENEW_SECS - 1);
    for day in 1..=2 {
        assert_eq!(renewals(&one), day - 1);
        let left = if day == 1 { 1 } else { RENEW_SECS };
        one.core.clock.advance(left);
        wait_until("the renewal", || {
            let newest = one.fake.newest_refresh_token();
            renewals(&one) == day && one.kept_refresh_token() == Some(newest)
        });
    }
    assert!(other.seen(Step::Probe).is_empty());
}

#[test]
fn stopping_waits_for_a_renewal() {
    let one = OneService::signed_in();
    one.fake.expire();
    let held = one.fake.hold(Step::Renew);
    let _waiting = one.call_apart();
    held.reached();
    let services = one.services();
    one.core.rt.block_on(async {
        let mut stopped = pin!(services.stop());
        let first = stopped
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        assert_eq!(first, Poll::Pending);
        held.release();
        stopped.await;
    });
    let newest = one.fake.newest_refresh_token();
    assert_eq!(one.kept_refresh_token(), Some(newest));
}

#[test]
fn stopping_does_not_wait_for_ever() {
    let one = OneService::signed_in_with(Hooks {
        stop_wait: Some(Duration::from_millis(50)),
        ..Hooks::default()
    });
    let started = Instant::now();
    let call_held = one.fake.hold(Step::Call);
    let _call = one.call_apart();
    call_held.reached();
    one.fake.expire();
    let renewal_held = one.fake.hold(Step::Renew);
    let _renewal = one.call_apart();
    renewal_held.reached();
    one.core.rt.block_on(one.services().stop());
    let OneService { core, fake: _fake } = one;
    drop(core);
    assert!(started.elapsed() < Duration::from_secs(25));
}

#[test]
fn a_refused_sign_in_in_an_event_stream_is_renewed() {
    let one = OneService::signed_in();
    for (at, open) in [false, true].into_iter().enumerate() {
        let calls = one.fake.calls().len();
        let refused = Reply::EventStream { status: 401, open };
        one.fake.answer_next(Step::Call, refused);
        one.call().unwrap();
        assert_eq!(renewals(&one), at + 1, "open {open}");
        assert_eq!(one.fake.calls().len(), calls + 2, "open {open}");
    }
}
