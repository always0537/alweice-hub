use hub_base::stop::{StopReason, StopRequest};
use tokio::sync::watch;

use super::ask_to_stop;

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
        ask_to_stop(&asked, body.as_bytes());
        let first = Some(StopRequest { reason });
        assert_eq!(*asked.borrow(), first, "{body}");
        ask_to_stop(&asked, br#"{"reason":"restart"}"#);
        assert_eq!(*asked.borrow(), first, "{body}");
    }
}
