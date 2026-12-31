use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hub_base::testing::wait_until;
use serde_json::json;

use super::*;
use crate::service::Service;
use crate::testing::one_service::{OneService, app_with_secret};
use crate::testing::{FakeService, Part, Seen, Step};

fn ended_grant(has_endpoint: bool) -> (FakeService, Seen) {
    let one = OneService::start(|fake| Service {
        revoke_grant_url: Some(fake.own_grant_url()),
        ..app_with_secret(fake.service())
    });
    if !has_endpoint {
        one.fake.without(Part::Revocation);
    }
    one.enter("12/34?5", Some("me")).unwrap();
    one.sign_in();
    let (services, slot) = (one.services(), one.slot());
    one.core.rt.block_on(services.sign_out(&slot)).unwrap();
    let revoked = || one.fake.seen(Step::Revoke);
    wait_until("the revocation", || !revoked().is_empty());
    let seen = revoked().remove(0);
    (one.fake, seen)
}

#[test]
fn ending_the_grant_where_the_service_says() {
    let (fake, seen) = ended_grant(false);
    assert_eq!(seen.path, "/applications/12%2F34%3F5/grant");
    let basic = format!("Basic {}", STANDARD.encode("12/34?5:me"));
    assert_eq!(seen.header("authorization"), Some(basic.as_str()));
    assert_eq!(seen.header("content-type"), Some("application/json"));
    let body = json!({ "access_token": fake.newest_access_token() });
    assert_eq!(seen.body, body);

    let (fake, seen) = ended_grant(true);
    assert_eq!(seen.path, "/revoke");
    assert_eq!(seen.body["token"], fake.newest_refresh_token());
}

#[test]
fn an_answer_from_another_address() {
    let one = OneService::start(|fake| fake.service());
    let another = format!("{}/", one.fake.issuer());
    let code = |issuer: Option<&str>| {
        let url = one.connect().unwrap();
        let code = Returned::Code(Secret(one.fake.authorize(&url)));
        one.come_back_with(&url, issuer, code)
    };
    assert_eq!(code(Some(&another)), Ok(()));

    one.fake.name_issuer();
    assert_eq!(code(Some(&one.fake.issuer())), Ok(()));
    assert_eq!(code(None), Ok(()));
    let exchanges = one.fake.seen(Step::Exchange).len();
    assert_eq!(code(Some(&another)), Err(SignInError::AnotherAddress));
    let denied = Returned::Error {
        code: "access_denied".to_string(),
        description: None,
    };
    let url = one.connect().unwrap();
    let refused = one.come_back_with(&url, Some(&another), denied);
    assert_eq!(refused, Err(SignInError::AnotherAddress));
    assert_eq!(one.fake.seen(Step::Exchange).len(), exchanges);
}
