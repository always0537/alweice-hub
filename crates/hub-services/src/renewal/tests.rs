use serde_json::json;

use crate::testing::Step;
use crate::testing::one_service::{CLIENT_SECRET, OneService};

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
