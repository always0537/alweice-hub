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
