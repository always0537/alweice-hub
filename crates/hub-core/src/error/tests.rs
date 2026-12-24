use axum::response::IntoResponse;
use serde_json::{Value, json};

use super::*;

#[tokio::test]
async fn machine_not_found_is_404_with_its_code() {
    let resp = ApiError::machine_not_found().into_response();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body,
        json!({"error": {"code": "MACHINE_NOT_FOUND", "message": "That machine is not on the list."}})
    );
}

#[test]
fn the_machine_routes_codes_have_their_statuses() {
    let cases = [
        (
            ApiError::invalid_name(),
            StatusCode::BAD_REQUEST,
            "INVALID_NAME",
        ),
        (
            ApiError::probe_expired(),
            StatusCode::NOT_FOUND,
            "PROBE_EXPIRED",
        ),
        (
            ApiError::unreachable(),
            StatusCode::FAILED_DEPENDENCY,
            "UNREACHABLE",
        ),
        (
            ApiError::timeout(),
            StatusCode::FAILED_DEPENDENCY,
            "TIMEOUT",
        ),
        (ApiError::ssh_missing(), StatusCode::CONFLICT, "SSH_MISSING"),
        (
            ApiError::invalid_target(),
            StatusCode::BAD_REQUEST,
            "INVALID_TARGET",
        ),
        (
            ApiError::host_key_unknown(),
            StatusCode::FAILED_DEPENDENCY,
            "HOST_KEY_UNKNOWN",
        ),
        (
            ApiError::host_key_mismatch(),
            StatusCode::FAILED_DEPENDENCY,
            "HOST_KEY_MISMATCH",
        ),
        (
            ApiError::auth_failed(),
            StatusCode::FAILED_DEPENDENCY,
            "AUTH_FAILED",
        ),
        (ApiError::duplicate_job(), StatusCode::CONFLICT, "DUPLICATE"),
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
            ApiError::machine_unreachable(),
            StatusCode::FAILED_DEPENDENCY,
            "MACHINE_UNREACHABLE",
            "Lost the connection to this machine.",
        ),
        (
            ApiError::not_forwarded(),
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
    let resp = ApiError::nothing_to_update().into_response();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body,
        json!({"error": {"code": "NOTHING_TO_UPDATE", "message": "Nothing to update."}})
    );
}

#[tokio::test]
async fn a_detail_stands_beside_the_message() {
    let resp = ApiError::bad_request("No.")
        .with_detail('😀')
        .into_response();
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body,
        json!({"error": {"code": "BAD_REQUEST", "message": "No.", "detail": "😀"}})
    );
}

#[test]
#[should_panic(expected = "loses its body behind a proxy")]
fn a_502_is_refused_in_a_debug_build() {
    ApiError::new(StatusCode::BAD_GATEWAY, "X", "x");
}

#[test]
#[should_panic(expected = "loses its body behind a proxy")]
fn a_504_is_refused_in_a_debug_build() {
    ApiError::new(StatusCode::GATEWAY_TIMEOUT, "X", "x");
}
