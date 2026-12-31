use serde_json::Value;

use super::*;

#[tokio::test]
async fn the_browser_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    let programs = || vec!["node.exe".to_string(), "python.exe".to_string()];
    for (error, status, code, message, named) in [
        (
            TerminalError::FolderNotFound,
            400,
            "FOLDER_NOT_FOUND",
            "That folder doesn't exist.",
            Value::Null,
        ),
        (
            TerminalError::ShellNotFound,
            400,
            "SHELL_NOT_FOUND",
            "That shell isn't available on this machine.",
            Value::Null,
        ),
        (
            TerminalError::StartFailed("no room".to_string()),
            422,
            "TERMINAL_START_FAILED",
            "Couldn't start the shell: no room",
            Value::Null,
        ),
        (
            TerminalError::NotFound,
            404,
            "TERMINAL_NOT_FOUND",
            "That terminal no longer exists.",
            Value::Null,
        ),
        (
            TerminalError::Busy(programs()),
            409,
            "TERMINAL_BUSY",
            "Programs are still running in this terminal.",
            json!(programs()),
        ),
        (
            TerminalError::EndFailed(programs()),
            500,
            "TERMINAL_END_FAILED",
            "Couldn't end: node.exe, python.exe.",
            json!(programs()),
        ),
        (
            TerminalError::AlreadyRunning,
            409,
            "TERMINAL_RUNNING",
            "This terminal is already running.",
            Value::Null,
        ),
        (
            TerminalError::HasEnded,
            409,
            "TERMINAL_ENDED",
            "This terminal has ended.",
            Value::Null,
        ),
    ] {
        let r = error.answer(&log);
        assert_eq!(r.status().as_u16(), status, "{code}");
        let body = axum::body::to_bytes(r.into_body(), 1024).await.unwrap();
        let told = serde_json::from_slice::<Value>(&body).unwrap()["error"].take();
        assert_eq!(
            (&told["code"], &told["message"]),
            (&json!(code), &json!(message))
        );
        assert_eq!(told["programs"], named);
    }
    let r = TerminalError::Internal("disk full".to_string()).answer(&log);
    assert_eq!(r.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = axum::body::to_bytes(r.into_body(), 1024).await.unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("disk full"));
}
