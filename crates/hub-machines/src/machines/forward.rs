//! An answer of this core's own is never `502` or `504`: a proxy in front replaces their body.

use axum::body::{Body, Bytes};
use axum::extract::rejection::PathRejection;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, VIA_BROWSER, VIA_HEADER};
use hub_base::body::idle_limited;
use hub_base::error::ApiError;
use hub_base::lock;
pub(crate) use hub_base::paths::raw_rest;
use hub_base::paths::{BODY_LIMIT, Forward, MESSAGE_BODY_LIMIT, PathRules};
use hub_live::caller::{LAUNCH_HEADER, SERVICES_HEADER};
use serde_json::{Value, json};

use super::socket::{self, Asked};
use super::{HttpClient, MachineId, Machines, Reason, Route};
use crate::MachinesState;
use crate::errors;
use crate::launches::Kind;

#[cfg(test)]
mod tests;

pub const FORWARD_PATH: &str = "/api/machines/{id}/api/{*rest}";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(FORWARD_PATH, any(forward))
}

pub fn is_forwarded(rules: &PathRules, rest: &str) -> bool {
    !rest.split('/').any(|s| s == "." || s == "..")
        && rules.forward_of(&format!("/api/{rest}")) != Forward::Refused
}

pub fn is_browser_only(rules: &PathRules, rest: &str) -> bool {
    rules.forward_of(&format!("/api/{rest}")) == Forward::BrowserOnly
}

fn is_streamed(rules: &PathRules, rest: &str) -> bool {
    rules.is_upload(&format!("/api/{rest}"), true)
}

fn takes_a_socket(rules: &PathRules, req: &Request, rest: &str, raw: &str) -> bool {
    req.method() == Method::GET
        && req.headers().contains_key(header::UPGRADE)
        && [rest, raw]
            .iter()
            .all(|rest| rules.is_socket(&format!("/api/{rest}")))
}

fn path_on_remote(raw: &str, uri: &Uri) -> String {
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("/api/{raw}{query}")
}

pub(super) fn started_of(rest: &str) -> Option<(Kind, &str)> {
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        ["sessions", id, ..] => Some((Kind::Session, id)),
        ["terminals", id, ..] => Some((Kind::Terminal, id)),
        _ => None,
    }
}

fn listed_at(method: &Method, rest: &str) -> Option<Kind> {
    match rest {
        "sessions" if method == Method::GET => Some(Kind::Session),
        "terminals" if method == Method::GET => Some(Kind::Terminal),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launching {
    Start,
    TakeOver,
}

fn launching(method: &Method, rest: &str) -> Option<Launching> {
    if method != Method::POST {
        return None;
    }
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        ["sessions"] | ["sessions", _, "resume"] | ["terminals"] | ["terminals", _, "start"] => {
            Some(Launching::Start)
        }
        ["sessions" | "terminals", _, "take-over"] => Some(Launching::TakeOver),
        _ => None,
    }
}

const HOP_BY_HOP: [HeaderName; 8] = [
    header::CONNECTION,
    HeaderName::from_static("keep-alive"),
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

fn without(headers: &HeaderMap, drop: &[HeaderName]) -> HeaderMap {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    let mut out = HeaderMap::new();
    for (name, value) in headers {
        if HOP_BY_HOP.contains(name) || named.contains(name) || drop.contains(name) {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    out
}

pub(crate) fn request_headers(incoming: &HeaderMap, host: &str, token: &str) -> HeaderMap {
    let mut out = without(
        incoming,
        &[
            header::COOKIE,
            header::AUTHORIZATION,
            header::ORIGIN,
            header::REFERER,
            header::HOST,
            header::CONTENT_LENGTH,
            HeaderName::from_static(VIA_HEADER),
            HeaderName::from_static(LAUNCH_HEADER),
            HeaderName::from_static(SERVICES_HEADER),
        ],
    );
    if let Ok(host) = HeaderValue::from_str(host) {
        out.insert(header::HOST, host);
    }
    if let Ok(bearer) = HeaderValue::from_str(&format!("Bearer {token}")) {
        out.insert(header::AUTHORIZATION, bearer);
    }
    out
}

/// A `Location` must not get through: a `307` makes the browser send the same request again,
/// signed in, to any route of this core. `NEL` and its kin would have it report this core's
/// addresses elsewhere.
pub(crate) fn response_headers(incoming: &HeaderMap) -> HeaderMap {
    without(
        incoming,
        &[
            header::SET_COOKIE,
            header::LOCATION,
            header::REFRESH,
            header::CONTENT_SECURITY_POLICY,
            header::CONTENT_SECURITY_POLICY_REPORT_ONLY,
            HeaderName::from_static("clear-site-data"),
            HeaderName::from_static("service-worker-allowed"),
            HeaderName::from_static("nel"),
            HeaderName::from_static("report-to"),
            HeaderName::from_static("reporting-endpoints"),
            header::STRICT_TRANSPORT_SECURITY,
            header::ALT_SVC,
            HeaderName::from_static(LAUNCH_HEADER),
        ],
    )
}

pub const OPAQUE: HeaderValue =
    HeaderValue::from_static("sandbox; default-src 'none'; frame-ancestors 'none'");

/// The remote's own policy counts for nothing: a hub that was replaced could send any, and its
/// page would run as this core's.
pub fn policy_of(rules: &PathRules, rest: &str, host: &str) -> HeaderValue {
    rules
        .policy_of(&format!("/api/{rest}"), host)
        .unwrap_or(OPAQUE)
}

async fn forward(
    State(state): State<MachinesState>,
    path: Result<Path<(String, String)>, PathRejection>,
    req: Request,
) -> Response {
    let Ok(Path((id, rest))) = path else {
        return ApiError::not_found().into_response();
    };
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let policy = policy_of(&state.rules, &rest, host);
    let mut resp = pass_on(&state, id, rest, req).await;
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp
}

async fn pass_on(state: &MachinesState, id: MachineId, rest: String, req: Request) -> Response {
    let Some(raw) = raw_rest(req.uri().path()).map(str::to_string) else {
        return ApiError::not_found().into_response();
    };
    // Both: the remote routes on the path as sent, and a decoded one must not slip through.
    let rules = &state.rules;
    if !is_forwarded(rules, &rest) || !is_forwarded(rules, &raw) {
        return errors::not_forwarded().into_response();
    }
    let mut extra = HeaderMap::new();
    if is_browser_only(rules, &rest) || is_browser_only(rules, &raw) {
        let auth = req.extensions().get::<Auth>().cloned().map(Extension);
        if let Err(refused) = lock::browser_sign_in(auth) {
            return refused;
        }
        extra.insert(VIA_HEADER, HeaderValue::from_static(VIA_BROWSER));
    }
    if takes_a_socket(rules, &req, &rest, &raw) {
        return pass_on_socket(state, id, &rest, &raw, req).await;
    }
    if state.machines.get(&id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let list = listed_at(req.method(), &rest);
    let first = match state.machines.route(&id) {
        Route::Up { base, host, token } => Target { base, host, token },
        Route::Offline => {
            return match list {
                Some(kind) => cached_list(state, &id, kind, "offline").await,
                None => ApiError::machine_offline().into_response(),
            };
        }
        Route::Incompatible => {
            return match list {
                Some(kind) => cached_list(state, &id, kind, "incompatible").await,
                None => ApiError::machine_incompatible().into_response(),
            };
        }
    };
    if req.method() == Method::PUT && rest == raw && is_streamed(rules, &raw) {
        return send_upload(state, &id, first, &raw, req, extra).await;
    }
    let (parts, body) = req.into_parts();
    let limit = rules.limit_of_request(parts.uri.path());
    let body = match axum::body::to_bytes(body, limit).await {
        Ok(body) => body,
        Err(_) => return ApiError::payload_too_large().into_response(),
    };
    let path = path_on_remote(&raw, &parts.uri);
    let launching = launching(&parts.method, &rest);
    let (machines, services) = (state.machines.clone(), state.services.clone());
    let sending = async move {
        let started = started_of(&rest);
        let _turn = match started {
            Some((_, started)) if launching.is_some() => {
                Some(machines.launches().turn(&id, started).await)
            }
            _ => None,
        };
        extra.extend(launch_header(&machines, &id, started).await);
        if launching == Some(Launching::Start)
            && Kind::of_path(&path) == Kind::Session
            && let Some(number) = services.send(&machines, &id).await
        {
            extra.insert(SERVICES_HEADER, number);
        }
        let first = if launching.is_some() {
            match machines.route(&id) {
                Route::Up { base, host, token } => Target { base, host, token },
                gone => return NotSent::Gone(gone).into_response(),
            }
        } else {
            first
        };
        let out = Outgoing {
            method: &parts.method,
            path: &path,
            headers: &parts.headers,
            extra,
            body,
        };
        send_to(&machines, &id, first, None, &out)
            .await
            .unwrap_or_else(NotSent::into_response)
    };
    if launching.is_none() {
        return sending.await;
    }
    // Its own task: a browser that goes away drops this handler, and the launch of a session that
    // starts all the same would be lost.
    match tokio::spawn(sending).await {
        Ok(resp) => resp,
        Err(e) => state.internal("pass on a session start", e).into_response(),
    }
}

pub(super) async fn launch_header(
    machines: &Machines,
    id: &MachineId,
    started: Option<(Kind, &str)>,
) -> Option<(HeaderName, HeaderValue)> {
    let (kind, started) = started?;
    let launch = machines.launches().get(id, kind, started).await?;
    let launch = HeaderValue::from_str(&launch).ok()?;
    Some((HeaderName::from_static(LAUNCH_HEADER), launch))
}

async fn pass_on_socket(
    state: &MachinesState,
    id: MachineId,
    rest: &str,
    raw: &str,
    req: Request,
) -> Response {
    let (mut parts, _) = req.into_parts();
    let auth = parts.extensions.get::<Auth>().cloned().map(Extension);
    let id_hash = match lock::browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    let asked = Asked {
        machine: id,
        rest: rest.to_string(),
        path: path_on_remote(raw, &parts.uri),
    };
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, state).await;
    socket::open(state, asked, id_hash, upgrade)
}

pub async fn forward_get(
    rules: &PathRules,
    machines: &Machines,
    id: &MachineId,
    rest: &str,
    extra: HeaderMap,
) -> Response {
    let bare = rest.split_once('?').map_or(rest, |(path, _)| path);
    if !is_forwarded(rules, bare) {
        return errors::not_forwarded().into_response();
    }
    if machines.get(id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let first = match machines.route(id) {
        Route::Up { base, host, token } => Target { base, host, token },
        Route::Offline => return ApiError::machine_offline().into_response(),
        Route::Incompatible => return ApiError::machine_incompatible().into_response(),
    };
    let path = format!("/api/{rest}");
    let none = HeaderMap::new();
    let out = Outgoing {
        method: &Method::GET,
        path: &path,
        headers: &none,
        extra,
        body: Bytes::new(),
    };
    send_to(machines, id, first, None, &out)
        .await
        .unwrap_or_else(NotSent::into_response)
}

pub(crate) async fn ask_machine(
    machines: &Machines,
    id: &MachineId,
    method: Method,
    path: &str,
    mut extra: HeaderMap,
    body: Option<Bytes>,
) -> Result<(StatusCode, Bytes), NotSent> {
    if body.is_some() {
        let json = HeaderValue::from_static("application/json");
        extra.insert(header::CONTENT_TYPE, json);
    }
    let to = match machines.route(id) {
        Route::Up { base, host, token } => Target { base, host, token },
        gone => return Err(NotSent::Gone(gone)),
    };
    let out = Outgoing {
        method: &method,
        path,
        headers: &HeaderMap::new(),
        extra,
        body: body.unwrap_or_default(),
    };
    let (parts, body) = send_to(machines, id, to, None, &out).await?.into_parts();
    let body = axum::body::to_bytes(body, MESSAGE_BODY_LIMIT)
        .await
        .map_err(|e| NotSent::Unreachable(e.to_string()))?;
    Ok((parts.status, body))
}

#[derive(Debug)]
pub(crate) enum NotSent {
    NotConnected(String),
    /// Also when only the far end of the forward was gone, which looks the same.
    Unreachable(String),
    Invalid,
    Gone(Route),
    HubMissing,
    TokenRenewed,
}

impl NotSent {
    fn into_response(self) -> Response {
        match self {
            NotSent::NotConnected(_) | NotSent::Unreachable(_) | NotSent::TokenRenewed => {
                errors::machine_unreachable()
            }
            NotSent::Invalid => ApiError::not_found(),
            NotSent::Gone(Route::Incompatible) => ApiError::machine_incompatible(),
            NotSent::Gone(_) | NotSent::HubMissing => ApiError::machine_offline(),
        }
        .into_response()
    }
}

pub(crate) async fn send_to(
    machines: &Machines,
    id: &MachineId,
    first: Target,
    base: Option<&str>,
    out: &Outgoing<'_>,
) -> Result<Response, NotSent> {
    let kind = Kind::of_path(out.path);
    match send(machines.http(), &first, out).await? {
        Tried::Answer(resp, launch) => {
            return Ok(kept(machines, id, kind, resp, launch).await);
        }
        Tried::AuthError => {}
    }
    if !machines.refresh_token(id).await {
        return Err(hub_missing(machines, id).await);
    }
    let again = match machines.route(id) {
        Route::Up {
            base: route_base,
            host,
            token,
        } => Target {
            base: base.map_or(route_base, str::to_string),
            host,
            token,
        },
        gone => return Err(NotSent::Gone(gone)),
    };
    match send(machines.http(), &again, out).await? {
        Tried::Answer(resp, launch) => Ok(kept(machines, id, kind, resp, launch).await),
        Tried::AuthError => Err(hub_missing(machines, id).await),
    }
}

pub(crate) async fn send_once(
    machines: &Machines,
    id: &MachineId,
    req: axum::http::Request<Body>,
) -> Result<Response, NotSent> {
    let kind = Kind::of_path(req.uri().path());
    match exchange(machines.http(), req).await? {
        Tried::Answer(resp, launch) => Ok(kept(machines, id, kind, resp, launch).await),
        Tried::AuthError if machines.refresh_token(id).await => Err(NotSent::TokenRenewed),
        Tried::AuthError => Err(hub_missing(machines, id).await),
    }
}

async fn kept(
    machines: &Machines,
    id: &MachineId,
    kind: Kind,
    resp: Response,
    launch: Option<HeaderValue>,
) -> Response {
    if let Some(launch) = launch.as_ref().and_then(|l| l.to_str().ok()) {
        machines.launches().keep(id, kind, launch).await;
    }
    resp
}

pub(crate) struct Target {
    pub(crate) base: String,
    pub(crate) host: String,
    pub(crate) token: String,
}

pub(crate) struct Outgoing<'a> {
    pub(crate) method: &'a Method,
    pub(crate) path: &'a str,
    pub(crate) headers: &'a HeaderMap,
    pub(crate) extra: HeaderMap,
    pub(crate) body: Bytes,
}

enum Tried {
    Answer(Response, Option<HeaderValue>),
    AuthError,
}

pub(crate) fn is_auth_error(status: StatusCode, body: &[u8]) -> bool {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::LOCKED => true,
        StatusCode::FORBIDDEN => {
            serde_json::from_slice::<Value>(body).is_ok_and(|v| v["error"]["code"] == "NO_PASSWORD")
        }
        _ => false,
    }
}

async fn hub_missing(machines: &Machines, id: &MachineId) -> NotSent {
    machines.disconnect(id, Reason::HubMissing).await;
    NotSent::HubMissing
}

async fn send(http: &HttpClient, to: &Target, out: &Outgoing<'_>) -> Result<Tried, NotSent> {
    let mut req = axum::http::Request::builder()
        .method(out.method.clone())
        .uri(format!("{}{}", to.base, out.path))
        .body(Body::from(out.body.clone()))
        .map_err(|_| NotSent::Invalid)?;
    *req.headers_mut() = request_headers(out.headers, &to.host, &to.token);
    req.headers_mut().extend(out.extra.clone());
    exchange(http, req).await
}

async fn send_upload(
    state: &MachinesState,
    id: &MachineId,
    to: Target,
    rest: &str,
    req: Request,
    extra: HeaderMap,
) -> Response {
    let (parts, body) = req.into_parts();
    let path = path_on_remote(rest, &parts.uri);
    let data = idle_limited(
        body.into_data_stream(),
        state.base_hooks.upload_idle(),
        None,
    );
    let Ok(mut out) = axum::http::Request::builder()
        .method(Method::PUT)
        .uri(format!("{}{path}", to.base))
        .body(Body::from_stream(data))
    else {
        return ApiError::not_found().into_response();
    };
    *out.headers_mut() = request_headers(&parts.headers, &to.host, &to.token);
    out.headers_mut().extend(extra);
    // The body is a stream, so the client library cannot know its length.
    if let Some(len) = parts.headers.get(header::CONTENT_LENGTH) {
        out.headers_mut()
            .insert(header::CONTENT_LENGTH, len.clone());
    }
    send_once(&state.machines, id, out)
        .await
        .unwrap_or_else(NotSent::into_response)
}

async fn exchange(http: &HttpClient, req: axum::http::Request<Body>) -> Result<Tried, NotSent> {
    let resp = http.request(req).await.map_err(|e| {
        if e.is_connect() {
            NotSent::NotConnected(e.to_string())
        } else {
            NotSent::Unreachable(e.to_string())
        }
    })?;
    let (parts, incoming) = resp.into_parts();
    let launch = parts.headers.get(LAUNCH_HEADER).cloned();
    let headers = response_headers(&parts.headers);
    let body = match parts.status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::LOCKED => {
            let whole = axum::body::to_bytes(Body::new(incoming), BODY_LIMIT)
                .await
                .map_err(|e| NotSent::Unreachable(e.to_string()))?;
            if is_auth_error(parts.status, &whole) {
                return Ok(Tried::AuthError);
            }
            Body::from(whole)
        }
        _ => Body::new(incoming),
    };
    let mut answer = Response::new(body);
    *answer.status_mut() = parts.status;
    *answer.headers_mut() = headers;
    Ok(Tried::Answer(answer, launch))
}

async fn cached_list(
    state: &MachinesState,
    id: &MachineId,
    kind: Kind,
    flag: &'static str,
) -> Response {
    let cache = state.machines.cached_list(id, kind).await;
    Json(offline_list(kind, cache, flag)).into_response()
}

fn offline_list(kind: Kind, cache: Option<String>, flag: &'static str) -> Value {
    let (key, mut body) = match kind {
        Kind::Session => ("sessions", json!({ "seq": 0, "run": "" })),
        Kind::Terminal => ("terminals", json!({})),
    };
    let list = cache
        .and_then(|c| serde_json::from_str::<Value>(&c).ok())
        .and_then(|mut v| match v.get_mut(key).map(Value::take) {
            Some(list @ Value::Array(_)) => Some(list),
            _ => None,
        });
    body[key] = list.unwrap_or_else(|| json!([]));
    body[flag] = json!(true);
    body
}
