//! `/api/machines/{id}/api/<rest>`: a request for a remote machine's hub, passed on as is to its
//! `/api/<rest>` through the forward (DESIGN-33 I4). This core's own sign-in gate has let it
//! through; what goes out carries the remote token instead of anything of this core's (cookie,
//! token, `Origin`), and what comes back carries nothing that acts on the browser beyond its
//! content: no cookie, no redirect, no policy of the remote's ([`response_headers`]). This core
//! puts its own policy on it ([`policy_of`]).
//!
//! The routes that only make sense for this core (its events, stopping it, signing in, the
//! browser's devices) are not passed on: [`is_forwarded`].
//!
//! A remote machine's files (`files/*`, PRD-37), signing in to its agents' accounts (PRD-45), its
//! plugins (`plugins*`, PRD-53) and its agents' prompts (`agents/prompts`, `agents/<id>/prompt`,
//! PRD-65) are a browser's only ([`is_browser_only`]): the request must come with this core's
//! sign-in cookie, and what goes out says so with `X-Alweice-Via: browser` (ADR-37-3). Without that
//! check, this core's token would read every connected machine's disk, and the links and codes of
//! the sign-ins there, and change what its agents run and are told.
//!
//! A request's body is read whole so it can be sent again with a new token, except an upload
//! (`PUT files/upload`, ADR-38-3), a save (`PUT files/edit`) and a picture for an agent
//! (`PUT attachments`): they may be large, so they are passed on as they come, with their `Content-Length`, and sent once only ([`send_upload`]).
//!
//! A session is talked to only by the Hub that started it or took it over (PRD-57). The remote
//! gives this core a launch for each it starts or takes over: it is kept here (`launches`), goes
//! out with every request about that session, and never reaches the browser.
//!
//! Every answer that is not the remote's own comes with this core's error body and never as
//! `502` or `504` (a proxy in front of this core replaces their body) or a bare 5xx (the web app
//! takes those for this core being unreachable). A remote that fails is `424`. The remote's
//! sign-in answers are never given back as they are: the browser would take them for its own
//! sign-in here ([`is_auth_error`]).

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Extension, Json, Router};
use serde_json::{Value, json};

use super::{HttpClient, MachineId, Machines, Reason, Route};
use crate::auth::{Auth, VIA_BROWSER, VIA_HEADER};
use crate::error::ApiError;
use crate::files::upload::idle_limited;
use crate::lock;
use crate::server::{AppState, BODY_LIMIT, body_limit_of};
use crate::sessions::LAUNCH_HEADER;

/// The `<rest>` of each request streamed when it is a `PUT` ([`send_upload`]).
const STREAMED: [&str; 3] = ["files/upload", "files/edit", "attachments"];

#[cfg(test)]
mod tests;

pub const FORWARD_PATH: &str = "/api/machines/{id}/api/{*rest}";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(FORWARD_PATH, any(forward))
}

/// `rest` itself, or `rest` followed by `/…`.
fn under(rest: &str, prefix: &str) -> bool {
    rest.strip_prefix(prefix)
        .is_some_and(|after| after.is_empty() || after.starts_with('/'))
}

/// Whether the remote's `/api/<rest>` is passed on. Not: `events` (this core relays them),
/// `hub/stop`, `hub/update` (only this core updates a remote, with the remote token; PRD-35),
/// `auth/*`, `activity`, `lock`, `unlock*`, `devices*`, `passkey/*`, `push/*` (this browser's
/// sign-in, lock, devices and pushes are this core's), `files/link*` (a file tab's link is
/// encrypted with this core's key, whatever machine it names), `files/view-token*` and
/// `files/view-text` (an html preview's token is this core's, checked by this core when the
/// preview reads, and the text handed in for it is kept with it), `transfers*` (the queue of
/// transfers is only this core's, PRD-39 I11), `launches` (which sessions are this core's),
/// `sessions/<id>/mail` (only a Hub says which session a mail is from, never a page),
/// `hub-requests/*` (what an agent there asked this Hub, and the answer), nor a path with a `.` or `..` segment, which could name one of those once resolved.
pub(crate) fn is_forwarded(rest: &str) -> bool {
    let segments: Vec<&str> = rest.split('/').collect();
    if segments.iter().any(|s| *s == "." || *s == "..") {
        return false;
    }
    if matches!(segments.as_slice(), ["sessions", _, "mail", ..]) {
        return false;
    }
    let refused = [
        "events",
        "hub/stop",
        "hub/update",
        "auth",
        "activity",
        "lock",
        "passkey",
        "push",
        "files/link",
        "files/view-token",
        "files/view-text",
        "transfers",
        "launches",
        "hub-requests",
    ];
    !(refused.iter().any(|p| under(rest, p))
        || rest.starts_with("unlock")
        || rest.starts_with("devices"))
}

/// Whether the remote's `/api/<rest>` is for a browser only there (`auth::allow_browser`), so
/// for one signed in here only.
fn is_browser_only(rest: &str) -> bool {
    under(rest, "files")
        || under(rest, "plugins")
        || matches!(
            rest.split('/').collect::<Vec<_>>().as_slice(),
            ["agents", "sign-ins" | "prompts"]
                | ["agents", _, "sign-in" | "prompt"]
                | ["agents", _, "sign-in", "code"]
                | ["quotas", _, "allow-extra"]
        )
}

fn session_of(rest: &str) -> Option<&str> {
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        ["sessions", id, ..] => Some(id),
        _ => None,
    }
}

/// Whether the request starts a session or takes one over, so its answer may give a launch.
fn is_launch(method: &Method, rest: &str) -> bool {
    method == Method::POST
        && matches!(
            rest.split('/').collect::<Vec<_>>().as_slice(),
            ["sessions"] | ["sessions", _, "resume" | "take-over"]
        )
}

/// Never passed on in either direction: they are about one connection, not the request.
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

/// `headers` without the hop-by-hop ones, those `Connection` names included, and `drop`.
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

/// The headers sent to the remote hub: the browser's (or CLI's) without this core's sign-in,
/// `Origin`, `Referer`, the hop-by-hop ones and any `X-Alweice-Via` (only this core says a request
/// is a browser's) and `X-Alweice-Launch` (only this core has launches), with the remote's `Host`
/// and token. The body is sent whole, so its length is the client library's to set (an upload puts
/// its own back, [`send_upload`]).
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

/// The headers given back: the remote's without the hop-by-hop ones, the launch, which is for this
/// core only, and those that would act on this core's origin in the browser. A `Location` is one: a `307` makes the browser send the
/// same request again, signed in, to any route of this core.
/// `NEL` and its kin would have it report this core's addresses elsewhere.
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

/// Everything of a remote's that this core knows no rule for: nothing in it runs or loads.
const OPAQUE: HeaderValue =
    HeaderValue::from_static("sandbox; default-src 'none'; frame-ancestors 'none'");

/// The policy of the remote's `/api/<rest>` when a browser asks this core, at `host`, for it: what
/// this core puts on its own content of that kind (PRD-60). The remote's own policy counts for
/// nothing, since a hub that was replaced could send any, and its page would run as this core's.
fn policy_of(rest: &str, host: &str) -> HeaderValue {
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        ["pictures", _, "view"] => crate::pictures::api::policy(host),
        ["files", "raw"] => crate::files::content::policy(host),
        ["attachments", _] => crate::attachments::api::POLICY,
        _ => OPAQUE,
    }
}

/// `<rest>` as the client sent it (not decoded): `/api/machines/<id>/api/<rest>`.
pub(crate) fn raw_rest(path: &str) -> Option<&str> {
    let after = path.strip_prefix("/api/machines/")?;
    let (_, rest) = after.split_once('/')?;
    rest.strip_prefix("api/")
}

async fn forward(
    State(state): State<Arc<AppState>>,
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
    let policy = policy_of(&rest, host);
    let mut resp = pass_on(&state, id, rest, req).await;
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp
}

async fn pass_on(state: &AppState, id: MachineId, rest: String, req: Request) -> Response {
    let Some(raw) = raw_rest(req.uri().path()).map(str::to_string) else {
        return ApiError::not_found().into_response();
    };
    // Both: the remote routes on the path as sent, and a decoded one must not slip through.
    if !is_forwarded(&rest) || !is_forwarded(&raw) {
        return ApiError::not_forwarded().into_response();
    }
    let mut extra = HeaderMap::new();
    if is_browser_only(&rest) || is_browser_only(&raw) {
        let auth = req.extensions().get::<Auth>().cloned().map(Extension);
        if let Err(refused) = lock::browser_sign_in(auth) {
            return refused;
        }
        extra.insert(VIA_HEADER, HeaderValue::from_static(VIA_BROWSER));
    }
    if state.machines.get(&id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let list = req.method() == Method::GET && rest == "sessions";
    let first = match state.machines.route(&id) {
        Route::Up { base, host, token } => Target { base, host, token },
        Route::Offline if list => return cached_list(state, &id, "offline").await,
        Route::Offline => return ApiError::machine_offline().into_response(),
        Route::Incompatible if list => return cached_list(state, &id, "incompatible").await,
        Route::Incompatible => return ApiError::machine_incompatible().into_response(),
    };
    if req.method() == Method::PUT && rest == raw && STREAMED.contains(&raw.as_str()) {
        return send_upload(state, &id, first, &raw, req, extra).await;
    }
    let (parts, body) = req.into_parts();
    // Whole, so the request can be sent again; the body limit layer bounds it.
    let limit = body_limit_of(parts.uri.path());
    let body = match axum::body::to_bytes(body, limit).await {
        Ok(body) => body,
        Err(_) => return ApiError::payload_too_large().into_response(),
    };
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let path = format!("/api/{raw}{query}");
    let launches = is_launch(&parts.method, &rest);
    let machines = state.machines.clone();
    let sending = async move {
        let session = session_of(&rest);
        let turn = match session {
            Some(session) if launches => Some(machines.launches().turn(&id, session).await),
            _ => None,
        };
        // Read only now: the one before may have got another.
        if let Some(session) = session
            && let Some(launch) = machines.launches().get(&id, session).await
            && let Ok(launch) = HeaderValue::from_str(&launch)
        {
            extra.insert(LAUNCH_HEADER, launch);
        }
        let first = match turn {
            None => first,
            // The machine may have connected again while this one waited.
            Some(_) => match machines.route(&id) {
                Route::Up { base, host, token } => Target { base, host, token },
                gone => return NotSent::Gone(gone).into_response(),
            },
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
    if !launches {
        return sending.await;
    }
    // In its own task: a browser that goes away meanwhile (a phone switching apps) must not lose
    // the launch of a session that starts all the same.
    match tokio::spawn(sending).await {
        Ok(resp) => resp,
        Err(e) => state.internal("pass on a session start", e).into_response(),
    }
}

/// `GET /api/<rest>` of machine `id`, sent by this core itself rather than passed on from a
/// client: `rest` holds the query, already percent-encoded (`files/raw?path=%2Fa.css`). Only
/// `extra` goes out besides the remote's `Host` and token. Answers as [`forward`] would.
pub(crate) async fn forward_get(
    state: &AppState,
    id: &MachineId,
    rest: &str,
    extra: HeaderMap,
) -> Response {
    let bare = rest.split_once('?').map_or(rest, |(path, _)| path);
    if !is_forwarded(bare) {
        return ApiError::not_forwarded().into_response();
    }
    if state.machines.get(id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let first = match state.machines.route(id) {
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
    send_to(&state.machines, id, first, None, &out)
        .await
        .unwrap_or_else(NotSent::into_response)
}

/// What became of a request that got no answer to give back (see [`send_to`]).
#[derive(Debug)]
pub(crate) enum NotSent {
    /// The connection could not be made: the machine's hub got nothing.
    NotConnected(String),
    /// The connection broke off before the whole answer: the machine's hub may have done what
    /// was asked. Also when only the far end of the forward was gone, which looks the same.
    Unreachable(String),
    /// The request could not be put together.
    Invalid,
    /// Its token was read again, and then the machine was no longer up.
    Gone(Route),
    /// The remote's sign-in turned it away and its token could not be read again: the machine
    /// was taken offline (`hub_missing`).
    HubMissing,
    /// A request sent once only was turned away at the remote's sign-in, and a new token was
    /// read: it can be sent again from the start.
    TokenRenewed,
}

impl NotSent {
    /// The answer [`forward`] gives for it.
    fn into_response(self) -> Response {
        match self {
            NotSent::NotConnected(_) | NotSent::Unreachable(_) | NotSent::TokenRenewed => {
                ApiError::machine_unreachable()
            }
            NotSent::Invalid => ApiError::not_found(),
            NotSent::Gone(Route::Incompatible) => ApiError::machine_incompatible(),
            NotSent::Gone(_) | NotSent::HubMissing => ApiError::machine_offline(),
        }
        .into_response()
    }
}

/// Sends `out` to machine `id` at `first`; when the remote's sign-in turns it away, reads the
/// machine's token again and sends it once more, to `base` when given and otherwise to the
/// route's (the `Host` and token are always the route's).
pub(crate) async fn send_to(
    machines: &Machines,
    id: &MachineId,
    first: Target,
    base: Option<&str>,
    out: &Outgoing<'_>,
) -> Result<Response, NotSent> {
    match send(machines.http(), &first, out).await? {
        Tried::Answer(resp, launch) => return Ok(kept(machines, id, resp, launch).await),
        Tried::AuthError => {}
    }
    // The remote core restarted with a new token, or its hub is gone: the request was turned
    // away at its sign-in gate, so sending it again is safe whatever the method.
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
        Tried::Answer(resp, launch) => Ok(kept(machines, id, resp, launch).await),
        Tried::AuthError => Err(hub_missing(machines, id).await),
    }
}

/// Sends `req`, whose body cannot be sent again, to machine `id`, once. When the
/// remote's sign-in turns it away, the machine's token is read again for the next request
/// ([`NotSent::TokenRenewed`]), or the machine goes offline when it cannot be.
pub(crate) async fn send_once(
    machines: &Machines,
    id: &MachineId,
    req: axum::http::Request<Body>,
) -> Result<Response, NotSent> {
    match exchange(machines.http(), req).await? {
        Tried::Answer(resp, launch) => Ok(kept(machines, id, resp, launch).await),
        Tried::AuthError if machines.refresh_token(id).await => Err(NotSent::TokenRenewed),
        Tried::AuthError => Err(hub_missing(machines, id).await),
    }
}

/// `resp`, once the launch it came with is kept.
async fn kept(
    machines: &Machines,
    id: &MachineId,
    resp: Response,
    launch: Option<HeaderValue>,
) -> Response {
    if let Some(launch) = launch.as_ref().and_then(|l| l.to_str().ok()) {
        machines.launches().keep(id, launch).await;
    }
    resp
}

/// Where one try goes: `base` (`http://127.0.0.1:<port>`) with the remote's `Host` and token.
pub(crate) struct Target {
    pub(crate) base: String,
    pub(crate) host: String,
    pub(crate) token: String,
}

/// The request as it goes out, every try the same.
pub(crate) struct Outgoing<'a> {
    pub(crate) method: &'a Method,
    /// With the query.
    pub(crate) path: &'a str,
    pub(crate) headers: &'a HeaderMap,
    /// Added after [`request_headers`], replacing any of the same name.
    pub(crate) extra: HeaderMap,
    pub(crate) body: Bytes,
}

enum Tried {
    /// To give to the client as it is, and the launch the remote gave with it, whatever its
    /// status.
    Answer(Response, Option<HeaderValue>),
    /// The remote's sign-in turned it away ([`is_auth_error`]).
    AuthError,
}

/// An answer of the remote's sign-in gate that must not reach the browser: the web app signs
/// out on `401`, takes `NO_PASSWORD` for this core having no password, and shows its lock
/// screen on `423`.
pub(crate) fn is_auth_error(status: StatusCode, body: &[u8]) -> bool {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::LOCKED => true,
        StatusCode::FORBIDDEN => {
            serde_json::from_slice::<Value>(body).is_ok_and(|v| v["error"]["code"] == "NO_PASSWORD")
        }
        _ => false,
    }
}

/// The remote's hub no longer lets this core in: the machine goes offline (`hub_missing`).
async fn hub_missing(machines: &Machines, id: &MachineId) -> NotSent {
    machines.disconnect(id, Reason::HubMissing).await;
    NotSent::HubMissing
}

/// One try.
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

/// A `PUT` of `rest`, one of [`STREAMED`] (ADR-38-3): the body goes on as it comes, never read
/// whole, so the request cannot be sent again. When the remote's sign-in turns it away, the machine's token is read
/// again for the next request and this one fails; the web app sends it once more.
async fn send_upload(
    state: &AppState,
    id: &MachineId,
    to: Target,
    rest: &str,
    req: Request,
    extra: HeaderMap,
) -> Response {
    let (parts, body) = req.into_parts();
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let data = idle_limited(
        body.into_data_stream(),
        state.config.hooks.upload_idle(),
        None,
    );
    let Ok(mut out) = axum::http::Request::builder()
        .method(Method::PUT)
        .uri(format!("{}/api/{rest}{query}", to.base))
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

/// Sends `req` to the remote it names. Only an answer that may be an auth error is read whole
/// (those are small); every other body is streamed.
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

/// `GET api/sessions` of a machine that is offline or incompatible (`flag`): the list as last
/// read from it, or an empty one. `seq` 0 and an empty `run` match no run of the remote.
async fn cached_list(state: &AppState, id: &MachineId, flag: &str) -> Response {
    let cache = state.machines.session_cache(id).await;
    let sessions = cache
        .and_then(|c| serde_json::from_str::<Value>(&c).ok())
        .and_then(|mut v| match v.get_mut("sessions").map(Value::take) {
            Some(list @ Value::Array(_)) => Some(list),
            _ => None,
        })
        .unwrap_or_else(|| json!([]));
    let mut body = json!({ "sessions": sessions, "seq": 0, "run": "" });
    body[flag] = json!(true);
    Json(body).into_response()
}
