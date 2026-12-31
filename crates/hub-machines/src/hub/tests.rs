use hub_base::stop::{StopReason, StopRequest};
use tokio::sync::watch;

use super::{API_VERSION, FEATURES, ask_to_stop, reason_of};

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
