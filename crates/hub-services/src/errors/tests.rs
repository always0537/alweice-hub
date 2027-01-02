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

#[test]
fn the_browser_is_told_of_its_own_app() {
    for (error, status, message) in [
        (
            SignInError::NoClientIdAndSecret,
            409,
            "Enter the Client ID and the client secret first.",
        ),
        (
            SignInError::WrongClientIdOrSecret,
            424,
            "Jira does not accept this Client ID and client secret.",
        ),
        (
            SignInError::AnotherAddress,
            424,
            "Jira did not accept the sign-in: The answer came from another address. Try signing \
             in again.",
        ),
    ] {
        let told = error.answer("Jira");
        assert_eq!(
            (told.status.as_u16(), told.message.as_str()),
            (status, message)
        );
    }
}

#[test]
fn the_agent_is_told() {
    for (error, message) in [
        (
            ServiceError::NotConnected,
            "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.",
        ),
        (
            ServiceError::SignInAgain,
            "Alweice Hub has to be signed in to Jira again. Ask the user to do it in Settings, \
             Services.",
        ),
        (
            ServiceError::Unreachable(Reason::Status(503)),
            "Could not reach Jira: It answered with error 503.",
        ),
        (
            ServiceError::Refused {
                status: None,
                said: "No such tool".to_string(),
            },
            "Jira refused: No such tool.",
        ),
        (
            ServiceError::Refused {
                status: Some(403),
                said: "No such tool.".to_string(),
            },
            "Jira refused: No such tool.",
        ),
        (
            ServiceError::Unknown,
            "It is not known whether this was done. Check before trying again.",
        ),
    ] {
        assert_eq!(error.message("Jira"), message);
    }
}

#[test]
fn the_browser_is_told_why_a_sign_in_failed() {
    for (error, status, code, message) in [
        (
            SignInError::Unsupported,
            409,
            "SERVICE_UNSUPPORTED",
            "This Hub can't sign in to Jira. Check for a newer Alweice Hub.",
        ),
        (
            SignInError::Cancelled,
            409,
            "SIGN_IN_CANCELLED",
            "You did not finish signing in. Try again when you are ready.",
        ),
        (
            SignInError::Forgotten,
            424,
            "SERVICE_FAILED",
            "Jira no longer knows this Hub. Try signing in again.",
        ),
        (
            SignInError::Slow,
            424,
            "SERVICE_FAILED",
            "Jira is slow to answer. Wait a minute. If you are still not signed in, try again.",
        ),
        (
            SignInError::NoClientId,
            409,
            "CONFLICT",
            "Enter the Client ID first.",
        ),
        (
            SignInError::UnknownClientId,
            424,
            "SERVICE_FAILED",
            "Jira does not know this Client ID.",
        ),
        (
            SignInError::Over,
            409,
            "SIGN_IN_OVER",
            "This sign-in is over. Start it again.",
        ),
        (
            SignInError::SamePerson("work".to_string()),
            409,
            "CONFLICT",
            "This is the same Jira account as work. Sign out on Jira's own site, then connect again.",
        ),
    ] {
        let told = error.answer("Jira");
        assert_eq!((told.status.as_u16(), told.code), (status, code));
        assert_eq!(told.message, message);
    }
}
