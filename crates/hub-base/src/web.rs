#[cfg(test)]
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state, map_response};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use http_body_util::Limited;
use tower::ServiceExt;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::auth::{self, AuthState};
use crate::error::ApiError;
use crate::guard;
use crate::paths::PathRules;

#[cfg(test)]
mod tests;

pub const CSP: &str =
    "default-src 'self'; img-src 'self' https: data: blob:; frame-ancestors 'none'";

pub fn layers(
    router: Router,
    auth: AuthState,
    rules: PathRules,
    hang: bool,
    fallback: Option<Router>,
) -> Router {
    // The last layer added runs first.
    router
        .fallback(move |req: Request| not_routed(fallback, req))
        .method_not_allowed_fallback(method_not_allowed)
        .layer(from_fn_with_state(
            (auth.clone(), rules.clone()),
            auth::gate,
        ))
        .layer(from_fn_with_state(rules.clone(), body_limit))
        .layer(from_fn_with_state((auth, rules), guard::middleware))
        .layer(map_response(json_413))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        ))
        .layer(from_fn_with_state(hang, hang_hook))
}

async fn not_routed(fallback: Option<Router>, req: Request) -> Response {
    match fallback {
        Some(fallback) if !guard::is_api_path(req.uri().path()) => {
            fallback.oneshot(req).await.into_response()
        }
        _ => ApiError::not_found().into_response(),
    }
}

async fn method_not_allowed() -> ApiError {
    ApiError::method_not_allowed()
}

const REFUSED_IDLE: Duration = Duration::from_secs(1);

const REFUSED_LIMIT: Duration = Duration::from_secs(3);

async fn body_limit(State(rules): State<PathRules>, req: Request, next: Next) -> Response {
    if guard::is_upload_request(&rules, req.method(), req.uri().path(), req.headers()) {
        return next.run(req).await;
    }
    let limit = rules.limit_of_request(req.uri().path());
    let declared = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > limit as u64) {
        tokio::spawn(read_away(req.into_body()));
        return ApiError::payload_too_large().into_response();
    }
    next.run(req.map(|body| Body::new(Limited::new(body, limit))))
        .await
}

/// Bytes that come after the connection is closed reset it, and the client's system may then
/// drop what it has not read of the answer (Windows does).
async fn read_away(body: Body) {
    let mut data = body.into_data_stream();
    let read = async {
        while let Ok(Some(Ok(_))) = tokio::time::timeout(REFUSED_IDLE, data.next()).await {}
    };
    let _ = tokio::time::timeout(REFUSED_LIMIT, read).await;
}

/// The body extractors answer 413 in plain text.
async fn json_413(resp: Response) -> Response {
    let is_json = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if resp.status() == StatusCode::PAYLOAD_TOO_LARGE && !is_json {
        return ApiError::payload_too_large().into_response();
    }
    resp
}

async fn hang_hook(State(hang): State<bool>, req: Request, next: Next) -> Response {
    if hang && guard::is_api_path(req.uri().path()) {
        std::future::pending::<()>().await;
    }
    next.run(req).await
}
