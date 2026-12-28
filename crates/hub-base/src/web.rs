//! The request checks in order (Host → method → Origin → Content-Type → body limit → sign-in →
//! routes) and the response headers every answer carries.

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

/// `router` behind every check. What it has no route for is a 404 under `/api`, and goes to
/// `fallback` elsewhere (without one, a 404 too); a wrong method is a 405. `hang`: `/api/*` is never
/// answered (`BaseHooks::hang`).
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
        .layer(from_fn_with_state(auth.clone(), auth::gate))
        .layer(from_fn_with_state(rules.clone(), body_limit))
        .layer(from_fn_with_state((auth, rules), guard::middleware))
        .layer(map_response(json_413))
        // Only when the route set none: the picture page sets its own (ADR-24-4). Every other
        // response gets this one.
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

/// How long the client of a refused request may send nothing before its connection is let go.
const REFUSED_IDLE: Duration = Duration::from_secs(1);

/// How long the body of a refused request is read at most.
const REFUSED_LIMIT: Duration = Duration::from_secs(3);

/// Every request's body but a streamed upload's (whose route sets a limit if it needs one;
/// a file's has none, decision 10) is at most [`PathRules::limit_of_request`] of its path: a longer
/// `Content-Length` is turned away here, and a body that turns out longer fails whoever reads it,
/// which answers 413.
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

/// Reads the body of a request already refused, and throws it away; the answer does not wait for
/// it. Bytes that come after the connection is closed reset it, and the client's system may then
/// drop what it has not read of the answer (Windows does).
async fn read_away(body: Body) {
    let mut data = body.into_data_stream();
    let read = async {
        while let Ok(Some(Ok(_))) = tokio::time::timeout(REFUSED_IDLE, data.next()).await {}
    };
    let _ = tokio::time::timeout(REFUSED_LIMIT, read).await;
}

/// The body extractors answer 413 in plain text; give it the API's error body.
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

/// `HUB_TEST_HANG`: API requests never get an answer.
async fn hang_hook(State(hang): State<bool>, req: Request, next: Next) -> Response {
    if hang && guard::is_api_path(req.uri().path()) {
        std::future::pending::<()>().await;
    }
    next.run(req).await
}
