use crate::sessions::SessionError;

#[test]
fn errors_of_teams_have_their_codes_and_messages() {
    for (err, status, code, message) in [
        (
            SessionError::StartedElsewhere,
            409,
            "STARTED_ELSEWHERE",
            "This session was started by another Hub.",
        ),
        (
            SessionError::NotAWorker,
            409,
            "NOT_A_WORKER",
            "This session is not a worker.",
        ),
        (
            SessionError::NoSuchReport,
            400,
            "BAD_REQUEST",
            "There is no report with that number yet.",
        ),
    ] {
        assert_eq!(err.status(), status, "{err:?}");
        assert_eq!(err.code(), code, "{err:?}");
        assert_eq!(err.to_string(), message, "{err:?}");
    }
}
