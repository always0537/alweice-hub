//! What the routes of this crate refuse with, besides what `hub_base::error` has.
//!
//! A failure out on another machine is 424 with this body, never 502 or 504, whose body a proxy
//! replaces, nor another 5xx: the web app takes those for the whole Hub being unreachable.

use axum::http::StatusCode;
use hub_base::error::ApiError;

#[cfg(test)]
mod tests;

/// A device of the device list (PRD-27) that is no longer signed in.
pub(crate) fn device_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "DEVICE_GONE",
        "That device is already signed out.",
    )
}

/// A push subscription (PRD-25) whose endpoint is not on one of the push services the
/// core sends to.
pub(crate) fn push_service_unknown() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "PUSH_SERVICE_UNKNOWN",
        "This browser's push service isn't supported.",
    )
}

/// The push service said a subscription is gone (404 or 410), now or before.
pub(crate) fn push_subscription_gone() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "PUSH_SUBSCRIPTION_GONE",
        "The browser's subscription is no longer valid.",
    )
}

/// The test notification did not get through: no connection, a timeout, or an error other
/// than 404 and 410. The subscription is saved.
pub(crate) fn push_send_failed() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "PUSH_SEND_FAILED",
        "Couldn't reach the push service.",
    )
}

/// A route only the CLI's token may use, called with a sign-in cookie.
pub(crate) fn token_required() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "TOKEN_REQUIRED",
        "This action is only available from the command line.",
    )
}

/// This machine's update (PRD-35) is already running: `message` is the core's own line, or
/// the line `update` printed when another install holds the install lock.
pub(crate) fn update_running(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "UPDATE_RUNNING", message)
}

/// `update --background` did not start; `message` says why.
pub(crate) fn update_start_failed(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "UPDATE_START_FAILED",
        message,
    )
}

/// `POST /api/update` with neither this machine nor any other to update (PRD-35).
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

/// A route of this Hub's own that the forwarding does not pass on (the events, stopping,
/// signing in and the browser's devices).
pub(crate) fn not_forwarded() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "NOT_FORWARDED",
        "This is not available on another machine.",
    )
}

/// A machine name that is not 1 to 40 characters once trimmed.
pub(crate) fn invalid_name() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "INVALID_NAME",
        "A machine name is 1 to 40 characters.",
    )
}

/// A host key check (probe) that is not there: never made, expired, used, or another
/// machine's.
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

/// No usable OpenSSH client on this computer.
pub(crate) fn ssh_missing() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SSH_MISSING",
        "This computer has no ssh. Install the OpenSSH client.",
    )
}

/// A target to add that is neither a `Host` of the ssh config nor `user@host[:port]`.
pub(crate) fn invalid_target() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "INVALID_TARGET",
        "Enter an SSH host from your config or user@host[:port].",
    )
}

/// ssh could not check a host key it needs before the machine's own: a jump host's.
pub(crate) fn host_key_unknown() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "HOST_KEY_UNKNOWN",
        "The jump host's key is not trusted yet. Connect to it once with ssh in a terminal first.",
    )
}

/// The machine's host key is not the one the user checked.
pub(crate) fn host_key_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "HOST_KEY_MISMATCH",
        "The host key changed since you checked it. Check it again.",
    )
}

/// The machine refused the hub's keys and the password.
pub(crate) fn auth_failed() -> ApiError {
    ApiError::new(
        StatusCode::FAILED_DEPENDENCY,
        "AUTH_FAILED",
        "Wrong password, or this account doesn't accept it.",
    )
}

/// The same machine (`user@host:port` as the ssh config resolves it) is being added already.
pub(crate) fn duplicate_job() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "DUPLICATE",
        "This machine is already being added.",
    )
}

// The ones below only end a job of adding a machine (`machine.add` `failed`); their status is never
// sent.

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

/// The hub being added is on the list already, as `name`.
pub(crate) fn duplicate(name: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "DUPLICATE",
        format!("This Hub is already on the list as \"{name}\"."),
    )
}

/// The program a remote machine's hub runs is not the official release it says it is.
pub(crate) fn unofficial_hub() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "UNOFFICIAL_HUB",
        "Alweice Hub on this machine isn't an official release.",
    )
}

/// Another program than the one the user was asked about runs on the machine by now.
pub(crate) fn build_changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "BUILD_CHANGED",
        "The program on this machine changed. Reconnect to check it again.",
    )
}

/// The hub being added is the one answering.
pub(crate) fn self_hub() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SELF",
        "This is the Hub you're using now.",
    )
}

/// The user cancelled the job.
pub(crate) fn cancelled() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CANCELLED", "Cancelled.")
}

/// `log` is the install's log on the machine, when its output named one.
pub(crate) fn install_failed(log: Option<&str>) -> ApiError {
    let message = match log {
        Some(log) => format!("Install failed on the machine. Log: {log}"),
        None => "Install failed on the machine.".to_string(),
    };
    ApiError::new(StatusCode::FAILED_DEPENDENCY, "INSTALL_FAILED", message)
}
