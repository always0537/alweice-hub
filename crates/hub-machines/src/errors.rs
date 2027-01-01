//! 424, never 502 or 504: a proxy replaces the body of those.

use axum::http::StatusCode;
use hub_base::error::ApiError;

#[cfg(test)]
mod tests;

pub(crate) fn device_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "DEVICE_GONE",
        "That device is already signed out.",
    )
}

pub(crate) fn push_service_unknown() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "PUSH_SERVICE_UNKNOWN",
        "This browser's push service isn't supported.",
    )
}

pub(crate) fn push_subscription_gone() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "PUSH_SUBSCRIPTION_GONE",
        "The browser's subscription is no longer valid.",
    )
}

pub(crate) fn push_send_failed() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "PUSH_SEND_FAILED",
        "Couldn't reach the push service.",
    )
}

pub(crate) fn update_running(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "UPDATE_RUNNING", message)
}

pub(crate) fn not_waiting() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NOT_WAITING",
        "This update isn't waiting.",
    )
}

pub(crate) fn update_start_failed(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "UPDATE_START_FAILED",
        message,
    )
}

pub(crate) fn nothing_to_update() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "NOTHING_TO_UPDATE",
        "Nothing to update.",
    )
}

pub(crate) fn machine_unreachable() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "MACHINE_UNREACHABLE",
        "Lost the connection to this machine.",
    )
}

pub(crate) fn not_forwarded() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "NOT_FORWARDED",
        "This is not available on another machine.",
    )
}

pub(crate) fn invalid_name() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "INVALID_NAME",
        "A machine name is 1 to 40 characters.",
    )
}

pub(crate) fn invalid_script(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "INVALID_SCRIPT", message)
}

pub(crate) fn probe_expired() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "PROBE_EXPIRED",
        "That host key check has expired. Check the host key again.",
    )
}

pub(crate) fn unreachable() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "UNREACHABLE",
        "Can't reach this machine.",
    )
}

pub(crate) fn timeout() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "TIMEOUT",
        "This machine didn't answer in time.",
    )
}

pub(crate) fn ssh_missing() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SSH_MISSING",
        "This computer has no ssh. Install the OpenSSH client.",
    )
}

pub(crate) fn invalid_target() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "INVALID_TARGET",
        "Enter an SSH host from your config or user@host[:port].",
    )
}

pub(crate) fn host_key_unknown() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "HOST_KEY_UNKNOWN",
        "The jump host's key is not trusted yet. Connect to it once with ssh in a terminal first.",
    )
}

pub(crate) fn host_key_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "HOST_KEY_MISMATCH",
        "The host key changed since you checked it. Check it again.",
    )
}

pub(crate) fn auth_failed() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "AUTH_FAILED",
        "Wrong password, or this account doesn't accept it.",
    )
}

pub(crate) fn duplicate_job() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "DUPLICATE",
        "This machine is already being added.",
    )
}

pub(crate) fn root_user() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "ROOT_USER",
        "Alweice Hub doesn't run as root. Use another account.",
    )
}

pub(crate) fn unsupported_os() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "UNSUPPORTED_OS",
        "This system isn't supported. Supported: Windows 11 24H2+ x64, Linux x86_64, Linux aarch64.",
    )
}

pub(crate) fn duplicate(name: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "DUPLICATE",
        format!("This Hub is already on the list as \"{name}\"."),
    )
}

pub(crate) fn unofficial_hub() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "UNOFFICIAL_HUB",
        "Alweice Hub on this machine isn't an official release.",
    )
}

pub(crate) fn build_changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "BUILD_CHANGED",
        "The program on this machine changed. Reconnect to check it again.",
    )
}

pub(crate) fn self_hub() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SELF",
        "This is the Hub you're using now.",
    )
}

pub(crate) fn cancelled() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CANCELLED", "Cancelled.")
}

pub(crate) fn install_failed(log: Option<&str>) -> ApiError {
    let message = match log {
        Some(log) => format!("Install failed on the machine. Log: {log}"),
        None => "Install failed on the machine.".to_string(),
    };
    ApiError::new(StatusCode::FAILED_DEPENDENCY, "INSTALL_FAILED", message)
}
