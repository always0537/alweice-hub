use axum::http::StatusCode;
use hub_agent::session::DriverError;

use super::*;

#[test]
fn errors_have_their_codes_and_messages() {
    let cases = [
        (
            SessionError::SessionNotFound,
            404,
            "SESSION_NOT_FOUND",
            "Session not found.",
        ),
        (
            SessionError::AgentNotFound,
            404,
            "AGENT_NOT_FOUND",
            "Agent not found.",
        ),
        (
            SessionError::RemoveAgentNotFound,
            404,
            "NOT_FOUND",
            "Agent not found.",
        ),
        (
            SessionError::AgentUnavailable("Run claude in a terminal to sign in".into()),
            409,
            "AGENT_UNAVAILABLE",
            "Run claude in a terminal to sign in",
        ),
        (
            SessionError::AlreadyAdded,
            409,
            "ALREADY_ADDED",
            "This session is already in the list.",
        ),
        (
            SessionError::CwdNotAbsolute("relative/x".into()),
            400,
            "CWD_NOT_ABSOLUTE",
            "relative/x isn't an absolute path.",
        ),
        (
            SessionError::CwdNotAbsolute(String::new()),
            400,
            "CWD_NOT_ABSOLUTE",
            "\"\" isn't an absolute path.",
        ),
        (
            SessionError::CwdNotFound("D:\\nowhere".into()),
            400,
            "CWD_NOT_FOUND",
            "D:\\nowhere doesn't exist or isn't a folder.",
        ),
        (
            SessionError::BadSessionId,
            400,
            "BAD_SESSION_ID",
            "Not a valid session id.",
        ),
        (
            SessionError::SessionNotInFolder,
            404,
            "SESSION_NOT_IN_FOLDER",
            "This session isn't in that folder.",
        ),
        (
            SessionError::ListFailed("The CLI wasn't found on PATH.".into()),
            502,
            "LIST_FAILED",
            "The CLI wasn't found on PATH.",
        ),
        (
            SessionError::Internal("disk I/O error".into()),
            500,
            "INTERNAL",
            "disk I/O error",
        ),
    ];
    for (err, status, code, message) in cases {
        assert_eq!(
            err.status(),
            StatusCode::from_u16(status).unwrap(),
            "{err:?}"
        );
        assert_eq!(err.code(), code, "{err:?}");
        assert_eq!(err.to_string(), message, "{err:?}");
    }
}

#[test]
fn driver_reasons() {
    let cases = [
        (
            DriverError::CliNotFound,
            "The CLI wasn't found on PATH.".to_string(),
        ),
        (
            DriverError::Spawn("access denied".into()),
            "Couldn't start the CLI: access denied".to_string(),
        ),
        (
            DriverError::Protocol("x".into()),
            "Unexpected reply from the CLI: x".to_string(),
        ),
        (
            DriverError::HistoryMissing,
            "This session's history is no longer available.".to_string(),
        ),
        (
            DriverError::Rejected("no".into()),
            DriverError::Rejected("no".into()).to_string(),
        ),
        (DriverError::Exited, DriverError::Exited.to_string()),
    ];
    for (err, reason) in cases {
        assert_eq!(driver_reason(&err), reason, "{err:?}");
    }
    assert_eq!(TIMEOUT_REASON, "No reply within 30 seconds.");
    assert_eq!(DRIVER_TIMEOUT, std::time::Duration::from_secs(30));
}
