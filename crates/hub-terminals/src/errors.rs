use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;

#[derive(Debug)]
pub(crate) enum TerminalError {
    FolderNotFound,
    ShellNotFound,
    StartFailed(String),
    NotFound,
    HasEnded,
    Internal(String),
}

impl TerminalError {
    pub(crate) fn answer(self, log: &Log) -> Response {
        let error = |status, code, message: &str| ApiError::new(status, code, message);
        match self {
            TerminalError::FolderNotFound => error(
                StatusCode::BAD_REQUEST,
                "FOLDER_NOT_FOUND",
                "That folder doesn't exist.",
            ),
            TerminalError::ShellNotFound => error(
                StatusCode::BAD_REQUEST,
                "SHELL_NOT_FOUND",
                "That shell isn't available on this machine.",
            ),
            TerminalError::StartFailed(reason) => error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "TERMINAL_START_FAILED",
                &format!("Couldn't start the shell: {reason}"),
            ),
            TerminalError::NotFound => error(
                StatusCode::NOT_FOUND,
                "TERMINAL_NOT_FOUND",
                "That terminal no longer exists.",
            ),
            TerminalError::HasEnded => error(
                StatusCode::CONFLICT,
                "TERMINAL_ENDED",
                "This terminal has ended.",
            ),
            TerminalError::Internal(reason) => internal(log, "terminals", reason),
        }
        .into_response()
    }
}
