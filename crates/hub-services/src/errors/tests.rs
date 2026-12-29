use super::*;

#[test]
fn what_a_service_says_is_made_fit_to_show() {
    assert_eq!(
        said([None, Some(" \n"), Some("no\u{7} way\nout")]).unwrap(),
        "no way out"
    );
    assert_eq!(
        said([Some("é".repeat(301).as_str())]).unwrap(),
        "é".repeat(300)
    );
    assert_eq!(said([None, Some("")]), None);
}

#[test]
fn the_browser_is_told() {
    let failed = |reason| SignInError::Unreachable(reason).answer("Jira");
    let slow = failed(Reason::Timeout);
    assert_eq!((slow.status.as_u16(), slow.code), (424, "SERVICE_FAILED"));
    assert_eq!(
        slow.message,
        "Could not reach Jira: It did not answer in time. Try again in a few minutes."
    );
    assert_eq!(
        failed(Reason::Proxy).message,
        "Could not reach Jira: The proxy did not work. Check HTTPS_PROXY."
    );
    for why in ["Not today", "Not today."] {
        assert_eq!(
            SignInError::Refused(why.to_string()).answer("Jira").message,
            "Jira did not accept the sign-in: Not today. Try signing in again."
        );
    }
}
