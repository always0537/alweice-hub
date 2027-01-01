#![cfg(feature = "testing")]

mod common;

use common::*;
use hub_base::clock::Clock;
use serde_json::json;

fn refresh(core: &TestCore) {
    core.clock.advance(1);
    let now = core.clock.now();
    core.state().services.refresh();
    wait_until("the list", || status(core).listed_at == Some(now));
}

#[test]
fn no_secret_gets_out() {
    let (core, cookie, fake) = start_with_jira();
    let mut said = String::new();
    let mut note = |r: Resp| {
        said += &format!("{:?} {}\n", r.headers, r.body);
        r.status
    };
    let url = page(&core, &cookie);
    assert_eq!(note(come_back(&core, &cookie, &fake, &url)), 200);
    wait_until_listed(&core);
    call(&core, "x", json!({})).unwrap();
    fake.expire();
    call(&core, "x", json!({})).unwrap();
    for reply in [
        Reply::Status(403),
        Reply::Status(500),
        Reply::RpcError("No".to_string()),
        Reply::Redirect(307),
        Reply::Drop,
        Reply::Garbled,
    ] {
        for step in [Step::Call, Step::List] {
            fake.answer_next(step, reply.clone());
        }
        call(&core, "x", json!({})).unwrap_err();
        core.state().services.refresh();
        wait_until("the list to fail", || status(&core).list_problem.is_some());
        refresh(&core);
        fake.expire();
        fake.answer_next(Step::Renew, reply.clone());
        call(&core, "x", json!({})).unwrap_err();
        fake.answer_next(Step::Exchange, reply);
        let url = page(&core, &cookie);
        assert_eq!(note(come_back(&core, &cookie, &fake, &url)), 424);
        call(&core, "x", json!({})).unwrap();
    }
    fake.expire();
    fake.answer_next(
        Step::Renew,
        Reply::OAuthError("invalid_grant".to_string(), "No".to_string()),
    );
    call(&core, "x", json!({})).unwrap_err();
    note(connect(&core, &cookie));
    fake.sign_in(&core, &cookie);
    fake.answer_next(Step::Revoke, Reply::Status(500));
    assert_eq!(note(disconnect(&core, &cookie)), 204);
    wait_until("the revocation in the log", || {
        core_log(&core).contains("revoke:")
    });

    said += &core_log(&core);
    let secrets = fake.secrets();
    assert!(secrets.len() > 20);
    for secret in secrets {
        assert!(!said.contains(&secret), "{secret} in {said}");
    }
}
