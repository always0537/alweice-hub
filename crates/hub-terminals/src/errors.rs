use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use serde_json::json;

#[derive(Debug)]
pub(crate) enum TerminalError {
    FolderNotFound,
    ShellNotFound,
    StartFailed(String),
    NotFound,
    Busy(Vec<String>),
    EndFailed(Vec<String>),
    AlreadyRunning,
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
            TerminalError::Busy(programs) => {
                return with_programs(
                    StatusCode::CONFLICT,
                    "TERMINAL_BUSY",
                    "Programs are still running in this terminal.",
                    &programs,
                );
            }
            TerminalError::EndFailed(programs) => {
                return with_programs(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "TERMINAL_END_FAILED",
                    &format!("Couldn't end: {}.", programs.join(", ")),
                    &programs,
                );
            }
            TerminalError::AlreadyRunning => error(
                StatusCode::CONFLICT,
                "TERMINAL_RUNNING",
                "This terminal is already running.",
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

fn with_programs(status: StatusCode, code: &str, message: &str, programs: &[String]) -> Response {
    let error = json!({ "code": code, "message": message, "programs": programs });
    (status, Json(json!({ "error": error }))).into_response()
}

#[cfg(test)]
mod tests;
