use axum::http::StatusCode;
use hub_base::error::ApiError;

pub(crate) fn cannot_sign_in(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CANNOT_SIGN_IN", message)
}

pub(crate) fn sign_in_changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SIGN_IN_CHANGED",
        "This sign-in is over or has moved on.",
    )
}

pub(crate) fn not_a_picture() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "NOT_A_PICTURE",
        "This is not a PNG, JPEG, GIF or WebP picture.",
    )
}
