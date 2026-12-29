//! The error body every non-2xx response carries:
//! `{"error": {"code": "NOT_FOUND", "message": "Not found."}}`. The web app shows `message` as is.
//! An error about one thing the web app names itself has it in `detail`, beside `message`.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::log::Log;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    /// Left out of the body when there is none.
    pub detail: Option<String>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        // A proxy in front of the core (Cloudflare Tunnel) puts its own page in place of the body
        // of these two. Something the core depends on failing is 424.
        debug_assert!(
            status != StatusCode::BAD_GATEWAY && status != StatusCode::GATEWAY_TIMEOUT,
            "{code}: {status} loses its body behind a proxy; use 424"
        );
        ApiError {
            status,
            code,
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(self, detail: impl Into<String>) -> ApiError {
        ApiError {
            detail: Some(detail.into()),
            ..self
        }
    }

    pub fn unauthorized() -> ApiError {
        Self::new(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Sign in first.")
    }

    pub fn no_password() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "NO_PASSWORD",
            "Set a password first: run alweice-hub password set in a terminal.",
        )
    }

    pub fn wrong_password() -> ApiError {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "WRONG_PASSWORD",
            "Wrong password.",
        )
    }

    pub fn too_many_attempts() -> ApiError {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "TOO_MANY_ATTEMPTS",
            "Too many attempts. Try again in a minute.",
        )
    }

    /// A request of a locked browser (PRD-27): only unlocking and signing in or out pass.
    pub fn locked() -> ApiError {
        Self::new(StatusCode::LOCKED, "LOCKED", "The Hub is locked.")
    }

    /// A route only a signed-in browser may use, called with the CLI's token.
    pub fn browser_only() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "BROWSER_ONLY",
            "This is only for a signed-in browser.",
        )
    }

    /// The fifth wrong password in a row on the lock screen: the sign-in is gone.
    pub fn unlock_signed_out() -> ApiError {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "UNLOCK_SIGNED_OUT",
            "Too many wrong passwords. You've been signed out.",
        )
    }

    /// A passkey cannot be used at the address of the request; `message` says why.
    pub fn passkey_unavailable(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::CONFLICT, "PASSKEY_UNAVAILABLE", message)
    }

    /// Adding a passkey later than a minute after signing in, without the password.
    pub fn password_required() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSWORD_REQUIRED",
            "Enter your password to set up fingerprint unlock.",
        )
    }

    /// No passkey challenge of this sign-in is valid (none given, expired or used).
    pub fn passkey_expired() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_EXPIRED",
            "That took too long. Try again.",
        )
    }

    /// A passkey registration that does not pass the checks.
    pub fn passkey_setup_failed() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_INVALID",
            "Couldn't set up fingerprint unlock. Try again.",
        )
    }

    /// A passkey whose key is neither ES256 nor RS256.
    pub fn passkey_unsupported() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_UNSUPPORTED",
            "This device's fingerprint unlock isn't supported.",
        )
    }

    /// Unlocking with a passkey on a device that has none.
    pub fn no_passkey() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "NO_PASSKEY",
            "Fingerprint unlock isn't set up on this device.",
        )
    }

    /// A passkey assertion that does not pass the checks.
    pub fn passkey_unlock_failed() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_INVALID",
            "Couldn't verify it's you. Try again or use your password.",
        )
    }

    pub fn cross_site() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "CROSS_SITE",
            "Cross-site request refused.",
        )
    }

    pub fn bad_host() -> ApiError {
        Self::new(StatusCode::MISDIRECTED_REQUEST, "BAD_HOST", "Unknown host.")
    }

    pub fn bad_request(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::BAD_REQUEST, "BAD_REQUEST", message)
    }

    pub fn git_not_found() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "GIT_NOT_FOUND",
            "Git isn't installed on this machine.",
        )
    }

    pub fn not_found() -> ApiError {
        Self::new(StatusCode::NOT_FOUND, "NOT_FOUND", "Not found.")
    }

    /// A machine id (PRD-33) that is not on the machine list; the forwarding, the machine
    /// routes and redeploying all answer with it.
    pub fn machine_not_found() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "MACHINE_NOT_FOUND",
            "That machine is not on the list.",
        )
    }

    // The forwarding to a machine (PRD-33): like the five below, the machine failing is 424, never
    // 502 or 504, whose body a proxy replaces, nor a 5xx without this body.

    pub fn machine_offline() -> ApiError {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "MACHINE_OFFLINE",
            "This machine is offline. Reconnect it first.",
        )
    }

    pub fn machine_incompatible() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_INCOMPATIBLE",
            "This machine runs a version of Alweice Hub that does not work with this one.",
        )
    }

    // The transfers between machines (PRD-39 I11). The web app does not show the codes of the
    // three machine errors: it looks at the machine again and says what it finds.

    /// A transfer's plan that is not kept (any more): the web app plans it again.
    pub fn plan_gone() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "PLAN_GONE",
            "This plan is no longer kept. Plan the transfer again.",
        )
    }

    pub fn transfer_not_found() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "TRANSFER_NOT_FOUND",
            "This transfer is no longer listed.",
        )
    }

    /// Machine `id` is offline or updating.
    pub fn machine_unavailable(id: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_UNAVAILABLE",
            format!("Machine {id} can't be used now."),
        )
    }

    /// Machine `id` runs a Hub without the file transfers.
    pub fn machine_outdated(id: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_OUTDATED",
            format!("Machine {id} can't be used now."),
        )
    }

    /// [`ApiError::machine_incompatible`] naming the machine.
    pub fn machine_incompatible_id(id: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_INCOMPATIBLE",
            format!("Machine {id} can't be used now."),
        )
    }

    // The machine routes (PRD-33) and adding a machine share the five below. A failure out on
    // the remote side is 424 with this body, never 502 or 504, whose body a proxy replaces, nor
    // another 5xx: the web app takes those for the whole Hub being unreachable.

    // The ones below only end a job of adding a machine (`machine.add` `failed`); their status
    // is never sent.

    /// Not in the API's list of common codes; `OPTIONS` (no CORS) and wrong methods get it.
    pub fn method_not_allowed() -> ApiError {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "Method not allowed.",
        )
    }

    pub fn payload_too_large() -> ApiError {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "Request too large.",
        )
    }

    pub fn unsupported_media_type() -> ApiError {
        Self::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "UNSUPPORTED_MEDIA_TYPE",
            "Send JSON.",
        )
    }

    /// The caller writes the cause to the log.
    pub fn internal() -> ApiError {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL",
            "Something went wrong; see logs/core.log.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": { "code": self.code, "message": self.message } });
        if let Some(detail) = self.detail {
            body["error"]["detail"] = json!(detail);
        }
        (self.status, axum::Json(body)).into_response()
    }
}

/// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold secrets.
pub fn internal(log: &Log, context: &str, err: impl std::fmt::Display) -> ApiError {
    log.error(&format!("{context}: {err}"));
    ApiError::internal()
}
