use axum::response::IntoResponse;
use serde_json::{Value, json};

use super::*;

#[test]
fn the_machine_routes_codes_have_their_statuses() {
    let cases = [
        (invalid_name(), StatusCode::BAD_REQUEST, "INVALID_NAME"),
        (probe_expired(), StatusCode::NOT_FOUND, "PROBE_EXPIRED"),
        (unreachable(), StatusCode::FAILED_DEPENDENCY, "UNREACHABLE"),
        (timeout(), StatusCode::FAILED_DEPENDENCY, "TIMEOUT"),
        (ssh_missing(), StatusCode::CONFLICT, "SSH_MISSING"),
        (invalid_target(), StatusCode::BAD_REQUEST, "INVALID_TARGET"),
        (
            host_key_unknown(),
            StatusCode::FAILED_DEPENDENCY,
            "HOST_KEY_UNKNOWN",
        ),
        (
            host_key_mismatch(),
            StatusCode::FAILED_DEPENDENCY,
            "HOST_KEY_MISMATCH",
        ),
        (auth_failed(), StatusCode::FAILED_DEPENDENCY, "AUTH_FAILED"),
        (duplicate_job(), StatusCode::CONFLICT, "DUPLICATE"),
    ];
    for (e, status, code) in cases {
        assert_eq!((e.status, e.code), (status, code));
    }
}

#[test]
fn the_forwarding_codes_have_their_statuses_and_messages() {
    let cases = [
        (
            ApiError::machine_offline(),
            StatusCode::SERVICE_UNAVAILABLE,
            "MACHINE_OFFLINE",
            "This machine is offline. Reconnect it first.",
        ),
        (
            ApiError::machine_incompatible(),
            StatusCode::CONFLICT,
            "MACHINE_INCOMPATIBLE",
            "This machine runs a version of Alweice Hub that does not work with this one.",
        ),
        (
            machine_unreachable(),
            StatusCode::FAILED_DEPENDENCY,
            "MACHINE_UNREACHABLE",
            "Lost the connection to this machine.",
        ),
        (
            not_forwarded(),
            StatusCode::NOT_FOUND,
            "NOT_FORWARDED",
            "This is not available on another machine.",
        ),
    ];
    for (e, status, code, message) in cases {
        assert_eq!(
            (e.status, e.code, e.message.as_str()),
            (status, code, message)
        );
    }
}

#[tokio::test]
async fn nothing_to_update_is_400_with_its_message() {
    let resp = nothing_to_update().into_response();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body,
        json!({"error": {"code": "NOTHING_TO_UPDATE", "message": "Nothing to update."}})
    );
}
