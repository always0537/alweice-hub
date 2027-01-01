#![cfg(feature = "testing")]

mod common;

use common::*;
use hub_services::Reason;
use serde_json::json;

fn signed_in(hooks: Hooks) -> (TestCore, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(Hooks {
        services: Some(vec![fake.service()]),
        ..hooks
    });
    fake.sign_in(&core, &cookie);
    (core, fake)
}

fn unreachable<T>(reason: Reason) -> Result<T, ServiceError> {
    Err(ServiceError::Unreachable(reason))
}

#[test]
fn a_call_follows_no_redirect() {
    let (mut core, fake) = signed_in(Hooks::default());
    let (connections, lists) = (
        fake.seen(Step::Initialize).len(),
        fake.seen(Step::List).len(),
    );
    core.restart();
    fake.answer_next(Step::Initialize, Reply::Redirect(307));
    assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Redirect));
    assert_eq!(fake.seen(Step::Initialize).len(), connections + 1);
    assert!(fake.calls().is_empty());

    fake.answer_next(Step::List, Reply::Redirect(307));
    assert_eq!(read_tools(&core), unreachable(Reason::Redirect));
    assert_eq!(fake.seen(Step::List).len(), lists + 1);

    for (at, status) in [307, 308].into_iter().enumerate() {
        fake.answer_next(Step::Call, Reply::Redirect(status));
        assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Redirect));
        assert_eq!(fake.calls().len(), at + 1);
    }
    assert_eq!(fake.elsewhere(), 0);
}
