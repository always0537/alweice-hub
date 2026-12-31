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
    pub detail: Option<String>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        // Cloudflare Tunnel puts its own page in place of the body of these two.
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

    pub fn locked() -> ApiError {
        Self::new(StatusCode::LOCKED, "LOCKED", "The Hub is locked.")
    }

    pub fn browser_only() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "BROWSER_ONLY",
            "This is only for a signed-in browser.",
        )
    }

    pub fn token_required() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "TOKEN_REQUIRED",
            "This action is only available from the command line.",
        )
    }

    pub fn unlock_signed_out() -> ApiError {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "UNLOCK_SIGNED_OUT",
            "Too many wrong passwords. You've been signed out.",
        )
    }

    pub fn passkey_unavailable(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::CONFLICT, "PASSKEY_UNAVAILABLE", message)
    }

    pub fn password_required() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSWORD_REQUIRED",
            "Enter your password to set up fingerprint unlock.",
        )
    }

    pub fn passkey_expired() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_EXPIRED",
            "That took too long. Try again.",
        )
    }

    pub fn passkey_setup_failed() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_INVALID",
            "Couldn't set up fingerprint unlock. Try again.",
        )
    }

    pub fn passkey_unsupported() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_UNSUPPORTED",
            "This device's fingerprint unlock isn't supported.",
        )
    }

    pub fn no_passkey() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "NO_PASSKEY",
            "Fingerprint unlock isn't set up on this device.",
        )
    }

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

    pub fn machine_not_found() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "MACHINE_NOT_FOUND",
            "That machine is not on the list.",
        )
    }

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

/// `context` and `err` must not hold secrets: they go to the log.
pub fn internal(log: &Log, context: &str, err: impl std::fmt::Display) -> ApiError {
    log.error(&format!("{context}: {err}"));
    ApiError::internal()
}
