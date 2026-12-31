use serde_json::json;

use crate::errors::ServiceError;
use crate::status::ServiceState;
use crate::testing::one_service::{CLIENT_SECRET, OneService};
use crate::testing::{Reply, Step};

#[test]
fn renewing_with_the_secret() {
    let one = OneService::with_app_secret();
    one.enter("12.34", Some(CLIENT_SECRET)).unwrap();
    one.sign_in();
    one.fake.expire();
    let services = one.services();
    let call = services.call("jira", "x", json!({}));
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
        let call = services.call("jira", "x", json!({}));
        let answer = one.core.rt.block_on(call);
        assert_eq!(answer, Err(ServiceError::SignInAgain), "{code}");
        assert_eq!(services.status()[0].state, ServiceState::SignInAgain);
        assert_eq!(one.slot().sign_in().unwrap().refresh_token, None);
    }
}
