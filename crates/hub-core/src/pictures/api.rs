//! The picture routes the web app uses: the page a picture is shown in (I2) and whether a
//! picture is still there (I3). Both sit under `/api`, behind the sign-in gate.
//!
//! The page runs the agent's scripts, so it is a sandbox of its own (ADR-24-4): its
//! `Content-Security-Policy` makes it an opaque origin that can reach nothing but the built-in
//! libraries, and the script put in front of the agent's (I5) blocks what the policy cannot.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rusqlite::OptionalExtension;
use serde_json::json;

use super::check::has_viewport;
use super::oldest_kept;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const PICTURE_PATH: &str = "/api/pictures/{id}";
pub(crate) const VIEW_PATH: &str = "/api/pictures/{id}/view";

/// The script put in front of every picture page (I5); `__T__` is replaced with the page's
/// token.
const FRAME_SCRIPT: &str = include_str!("frame.js");

const VIEWPORT: &str = r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#;

/// What the page of a missing or expired picture shows after the script.
const EXPIRED: &str = r#"<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Picture expired</title><p style="font:14px sans-serif">Picture expired</p>"#;

pub(crate) fn routes() -> Router<Arc<AppState>> {
    let router = Router::new()
        .route(PICTURE_PATH, get(status))
        .route(VIEW_PATH, get(view));
    #[cfg(feature = "test-hooks")]
    let router = router.route(TEST_PATH, axum::routing::post(store_for_test));
    router
}

/// 32 lowercase hexadecimal characters: the form of every picture id.
fn is_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The `t` of the query when it is 16 to 64 ASCII letters and digits; anything else is as if
/// there were none.
fn token(uri: &Uri) -> Option<&str> {
    uri.query()?
        .split('&')
        .filter_map(|pair| pair.strip_prefix("t="))
        .next()
        .filter(|t| (16..=64).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The policy of a picture page served under `host` (the request's `Host`, which the guard
/// already checked). A sandboxed page has an opaque origin, so the sources name both schemes
/// instead of relying on `'self'`.
///
/// `machines::forward` puts it on a remote machine's picture page too.
pub(crate) fn policy(host: &str) -> HeaderValue {
    HeaderValue::from_str(&csp(host))
        .unwrap_or_else(|_| HeaderValue::from_static("sandbox; default-src 'none'"))
}

fn csp(host: &str) -> String {
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' \
         http://{host}/picture-lib/ https://{host}/picture-lib/; style-src 'unsafe-inline'; \
         img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; \
         frame-src 'none'; worker-src 'none'; form-action 'none'; base-uri 'none'; \
         frame-ancestors http://{host} https://{host}"
    )
}

/// `<!DOCTYPE html>` and the I5 script with `token` in it. The doctype comes first: anything
/// before it would put the page in quirks mode.
fn page_start(token: Option<&str>) -> String {
    format!(
        "<!DOCTYPE html><script>{}</script>",
        FRAME_SCRIPT
            .trim_end()
            .replace("__T__", token.unwrap_or(""))
    )
}

/// A picture page: `body` with the headers every picture page carries.
fn page(status: StatusCode, headers: &HeaderMap, body: String) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let mut resp = (status, body).into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(header::CONTENT_SECURITY_POLICY, policy(host));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    resp
}

/// The copy of picture `id` (empty unless `with_html`), unless it is missing or expired.
async fn find(state: &AppState, id: &str, with_html: bool) -> Result<Option<Vec<u8>>, ApiError> {
    if !is_id(id) {
        return Ok(None);
    }
    let id = id.to_string();
    let oldest = oldest_kept(state.config.clock.now());
    let sql = if with_html {
        "SELECT html FROM pictures WHERE id = ?1 AND created_at >= ?2"
    } else {
        "SELECT X'' FROM pictures WHERE id = ?1 AND created_at >= ?2"
    };
    state
        .db
        .call(move |conn| {
            conn.query_row(sql, rusqlite::params![id, oldest], |r| r.get(0))
                .optional()
        })
        .await
        .map_err(|e| state.internal("Could not read a picture", e))
}

/// `GET /api/pictures/{id}/view?t=<token>` (I2).
async fn view(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let html = match find(&state, &id, true).await {
        Ok(html) => html,
        Err(e) => return e.into_response(),
    };
    let mut body = page_start(token(&uri));
    let Some(html) = html else {
        body.push_str(EXPIRED);
        return page(StatusCode::NOT_FOUND, &headers, body);
    };
    let html = String::from_utf8_lossy(&html);
    if !has_viewport(&html) {
        body.push_str(VIEWPORT);
    }
    body.push_str(&html);
    page(StatusCode::OK, &headers, body)
}

/// `GET /api/pictures/{id}` (I3).
async fn status(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match find(&state, &id, false).await {
        Ok(Some(_)) => Json(json!({ "id": id })).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => e.into_response(),
    }
}

/// Stores a picture without any check, for the web app's browser tests (test builds only).
#[cfg(feature = "test-hooks")]
pub(crate) const TEST_PATH: &str = "/api/test/pictures";

/// `POST /api/test/pictures` (test builds only): `{"session": string, "path": string,
/// "title": string | null, "html": string, "createdAt": number | null}` is stored as is, as
/// `render_html` would after its checks; `createdAt` (unix milliseconds) defaults to now.
/// Answers `{"id": "<id>"}`.
#[cfg(feature = "test-hooks")]
async fn store_for_test(
    State(state): State<Arc<AppState>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    use crate::body::{object, string_field};
    use serde_json::Value;

    let fields = (|| {
        let body = object(body)?;
        let session = string_field(&body, "session")?.to_string();
        let path = string_field(&body, "path")?.to_string();
        let html = string_field(&body, "html")?.to_string();
        let title = match body.get("title") {
            None | Some(Value::Null) => None,
            Some(Value::String(t)) => Some(t.clone()),
            Some(_) => return Err(ApiError::bad_request("\"title\" must be a string or null.")),
        };
        let created_at = match body.get("createdAt") {
            None | Some(Value::Null) => state.config.clock.now() * 1000,
            Some(v) => v.as_i64().ok_or_else(|| {
                ApiError::bad_request("\"createdAt\" must be a whole number or null.")
            })?,
        };
        Ok((session, path, html, title, created_at))
    })();
    let (session, path, html, title, created_at) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    let id = crate::ids::new_hex_id();
    let row_id = id.clone();
    let saved = state
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO pictures (id, session, title, path, html, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![row_id, session, title, path, html.into_bytes(), created_at],
            )
        })
        .await;
    match saved {
        Ok(_) => Json(json!({ "id": id })).into_response(),
        Err(e) => state
            .internal("Could not store a test picture", e)
            .into_response(),
    }
}
