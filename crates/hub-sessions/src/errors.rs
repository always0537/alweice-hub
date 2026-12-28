//! What the routes of this crate refuse with, besides [`SessionError`](crate::sessions::SessionError).

use axum::http::StatusCode;
use hub_base::error::ApiError;

/// An agent whose status keeps it from signing in; `message` is that status's hint.
pub(crate) fn cannot_sign_in(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CANNOT_SIGN_IN", message)
}

/// A code for a sign-in that is over, was started again, or does not wait for one.
pub(crate) fn sign_in_changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SIGN_IN_CHANGED",
        "This sign-in is over or has moved on.",
    )
}

/// An upload to `/api/attachments` of anything but a picture the agents take.
pub(crate) fn not_a_picture() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "NOT_A_PICTURE",
        "This is not a PNG, JPEG, GIF or WebP picture.",
    )
}
