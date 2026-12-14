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
            StatusCode::BAD_GATEWAY,
            "UNREACHABLE",
        ),
        (ApiError::timeout(), StatusCode::BAD_GATEWAY, "TIMEOUT"),
        (ApiError::ssh_missing(), StatusCode::CONFLICT, "SSH_MISSING"),
    ];
    for (e, status, code) in cases {
        assert_eq!((e.status, e.code), (status, code));
    }
}
