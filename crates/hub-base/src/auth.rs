use std::sync::Arc;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::API_VERSION;
use crate::config::CoreConfig;
use crate::error::{self, ApiError};
use crate::guard::is_api_path;
use crate::ids::new_hex_id;
use crate::lock::device::device_name;
use crate::lock::{Device, Locks, allowed_while_locked, read_device, state_fields, user_agent};
use crate::log::Log;
use crate::paths::PathRules;
use crate::view_pass::{ViewPasses, expired_page, pass_of};
use crate::{BaseHooks, Db, random_secret};

#[cfg(test)]
mod tests;

pub const STATE_PATH: &str = "/api/auth/state";
pub const LOGIN_PATH: &str = "/api/auth/login";
pub const LOGOUT_PATH: &str = "/api/auth/logout";

pub const MIN_PASSWORD_CHARS: usize = 8;
pub const MAX_PASSWORD_CHARS: usize = 1024;

pub const SESSION_SECS: i64 = 30 * 24 * 60 * 60;
pub const EXTEND_EVERY_SECS: i64 = 60;
pub const MAX_FAILURES: u32 = 5;
pub const LOCK_SECS: i64 = 60;

pub fn check_new_password(first: &str, second: &str) -> Result<(), &'static str> {
    if first != second {
        return Err("Passwords don't match.");
    }
    let chars = first.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        return Err("Password must be at least 8 characters.");
    }
    if chars > MAX_PASSWORD_CHARS {
        return Err("Password must be at most 1024 characters.");
    }
    Ok(())
}

#[derive(Debug)]
pub enum SetPasswordError {
    Hash(String),
    Sqlite(rusqlite::Error),
}

impl std::fmt::Display for SetPasswordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetPasswordError::Hash(e) => write!(f, "Cannot hash the password: {e}"),
            SetPasswordError::Sqlite(e) => write!(f, "Cannot save the password: {e}"),
        }
    }
}

impl std::error::Error for SetPasswordError {}

pub fn set_password(conn: &mut Connection, password: &str) -> Result<(), SetPasswordError> {
    let hash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|e| SetPasswordError::Hash(e.to_string()))?
        .to_string();
    let tx = conn.transaction().map_err(SetPasswordError::Sqlite)?;
    tx.execute(
        "INSERT INTO auth (id, password_hash) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET password_hash = excluded.password_hash",
        [hash],
    )
    .map_err(SetPasswordError::Sqlite)?;
    tx.execute("DELETE FROM login_sessions", [])
        .map_err(SetPasswordError::Sqlite)?;
    tx.commit().map_err(SetPasswordError::Sqlite)
}

pub fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

pub fn sha256_hex(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Compares without stopping at the first difference.
pub fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

#[derive(Default)]
struct LoginLimiter {
    failures: u32,
    locked_until: i64,
}

#[derive(Clone, Debug)]
pub enum Auth {
    Bearer,
    Cookie { id_hash: String },
}

pub const VIA_HEADER: &str = "x-alweice-via";
pub const VIA_BROWSER: &str = "browser";

pub fn allow_browser(auth: Option<&Auth>, headers: &HeaderMap) -> Result<(), ApiError> {
    match auth {
        Some(Auth::Cookie { .. }) => Ok(()),
        Some(Auth::Bearer) => {
            let mut via = headers.get_all(VIA_HEADER).iter();
            match (via.next(), via.next()) {
                (Some(v), None) if v.as_bytes() == VIA_BROWSER.as_bytes() => Ok(()),
                _ => Err(ApiError::browser_only()),
            }
        }
        None => Err(ApiError::browser_only()),
    }
}

pub fn cookie_name(port: u16) -> String {
    format!("alweice_session_{port}")
}

pub fn cleared_cookie(port: u16) -> HeaderValue {
    set_cookie(port, "", 0)
}

fn set_cookie(port: u16, value: &str, max_age: i64) -> HeaderValue {
    let v = format!(
        "{}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}",
        cookie_name(port)
    );
    HeaderValue::from_str(&v).expect("cookie values are base64url")
}

#[doc(hidden)]
pub fn cookie_value(headers: &HeaderMap, port: u16) -> Option<String> {
    let name = cookie_name(port);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

struct Session {
    id_hash: String,
    device: Device,
    refreshed_cookie: Option<String>,
}

#[derive(Clone)]
pub struct AuthState {
    pub port: u16,
    pub config: CoreConfig,
    pub db: Db,
    pub log: Log,
    pub hooks: BaseHooks,
    pub locks: Arc<Locks>,
    pub view_passes: Arc<ViewPasses>,
    login_limiter: Arc<tokio::sync::Mutex<LoginLimiter>>,
}

pub fn routes(state: AuthState) -> Router {
    Router::new()
        .route(STATE_PATH, get(self::state))
        .route(LOGIN_PATH, post(login))
        .route(LOGOUT_PATH, post(logout))
        .with_state(state)
}

impl AuthState {
    pub fn new(port: u16, config: CoreConfig, db: Db, log: Log, hooks: BaseHooks) -> AuthState {
        AuthState {
            port,
            config,
            db,
            log,
            hooks,
            locks: Arc::default(),
            view_passes: Arc::default(),
            login_limiter: Arc::default(),
        }
    }

    /// Logged: `context` and `err` must not hold secrets.
    pub fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    pub async fn password_hash(&self) -> Result<Option<String>, ApiError> {
        self.db
            .call(|c| {
                c.query_row("SELECT password_hash FROM auth WHERE id = 1", [], |r| {
                    r.get(0)
                })
                .optional()
            })
            .await
            .map_err(|e| self.internal("read auth", e))
    }

    pub async fn sign_in_alive(&self, id_hash: &str) -> Result<bool, String> {
        let now = self.config.clock.now();
        let key = id_hash.to_string();
        let row = self.db.call(move |c| sign_in_row(c, &key)).await?;
        Ok(row.is_some_and(|(expires_at, _)| expires_at > now))
    }

    async fn passed_sign_in(&self, pass: &str, path: &str) -> Result<Option<String>, ApiError> {
        let now = self.config.clock.now();
        let Some(id_hash) = self.view_passes.sign_in_for(pass, path, now) else {
            return Ok(None);
        };
        let alive = self
            .sign_in_alive(&id_hash)
            .await
            .map_err(|e| self.internal("read sign-in", e))?;
        Ok(alive.then_some(id_hash))
    }

    async fn session(&self, headers: &HeaderMap) -> Result<Option<Session>, ApiError> {
        let Some(value) = cookie_value(headers, self.port) else {
            return Ok(None);
        };
        let id_hash = sha256_hex(&value);
        let now = self.config.clock.now();
        let key = id_hash.clone();
        let agent = user_agent(headers).to_string();
        let found = self
            .db
            .call(move |c| match sign_in_row(c, &key)? {
                None => Ok(None),
                Some((expires_at, _)) if expires_at <= now => {
                    c.execute("DELETE FROM login_sessions WHERE id_hash = ?1", [&key])?;
                    Ok(None)
                }
                Some((_, extended_at)) => {
                    let extended = now - extended_at >= EXTEND_EVERY_SECS;
                    if extended {
                        c.execute(
                            "UPDATE login_sessions SET expires_at = ?1, extended_at = ?2
                                 WHERE id_hash = ?3",
                            params![now + SESSION_SECS, now, key],
                        )?;
                    }
                    Ok(Some((extended, read_device(c, &key, &agent)?)))
                }
            })
            .await
            .map_err(|e| self.internal("read sign-in", e))?;
        Ok(found.map(|(extended, device)| Session {
            id_hash,
            device,
            refreshed_cookie: extended.then_some(value),
        }))
    }
}

fn sign_in_row(c: &Connection, id_hash: &str) -> rusqlite::Result<Option<(i64, i64)>> {
    c.query_row(
        "SELECT expires_at, extended_at FROM login_sessions WHERE id_hash = ?1",
        [id_hash],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn with_refresh(mut resp: Response, port: u16, session: &Session) -> Response {
    if let Some(value) = &session.refreshed_cookie
        && !resp.headers().contains_key(header::SET_COOKIE)
    {
        resp.headers_mut()
            .insert(header::SET_COOKIE, set_cookie(port, value, SESSION_SECS));
    }
    resp
}

pub(crate) async fn gate(
    State((state, rules)): State<(AuthState, PathRules)>,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    if !is_api_path(path) || path == STATE_PATH || path == LOGIN_PATH {
        return next.run(req).await;
    }
    if bearer(req.headers()).is_some_and(|t| same_secret(t, &state.config.token)) {
        req.extensions_mut().insert(Auth::Bearer);
        return next.run(req).await;
    }
    match state.password_hash().await {
        Err(e) => return e.into_response(),
        Ok(None) => return ApiError::no_password().into_response(),
        Ok(Some(_)) => {}
    }
    let pass = pass_of(&rules, req.method(), req.uri());
    if let Some(pass) = pass {
        match state.passed_sign_in(pass, req.uri().path()).await {
            Err(e) => return e.into_response(),
            Ok(Some(id_hash)) => {
                req.extensions_mut().insert(Auth::Cookie { id_hash });
                return next.run(req).await;
            }
            Ok(None) => {}
        }
    }
    let refused = |error: ApiError| match pass {
        Some(_) => expired_page(),
        None => error.into_response(),
    };
    match state.session(req.headers()).await {
        Err(e) => e.into_response(),
        Ok(None) => {
            let mut resp = refused(ApiError::unauthorized());
            if let Some(value) = cookie_value(req.headers(), state.port) {
                state.locks.remove(&sha256_hex(&value));
                resp.headers_mut()
                    .insert(header::SET_COOKIE, cleared_cookie(state.port));
            }
            resp
        }
        Ok(Some(session)) => {
            let now = state.config.clock.now();
            if state
                .locks
                .is_locked(&session.id_hash, now, state.lock_after_secs())
                && !allowed_while_locked(req.method(), req.uri().path())
            {
                let resp = refused(ApiError::locked());
                return with_refresh(resp, state.port, &session);
            }
            req.extensions_mut().insert(Auth::Cookie {
                id_hash: session.id_hash.clone(),
            });
            let resp = next.run(req).await;
            with_refresh(resp, state.port, &session)
        }
    }
}

pub(crate) async fn state(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let password_set = match state.password_hash().await {
        Ok(h) => h.is_some(),
        Err(e) => return e.into_response(),
    };
    let session = if password_set {
        match state.session(&headers).await {
            Ok(s) => s,
            Err(e) => return e.into_response(),
        }
    } else {
        None
    };
    let mut body = json!({
        "api": API_VERSION,
        "passwordSet": password_set,
        "signedIn": session.is_some(),
    });
    let sign_in = session.as_ref().map(|s| (s.id_hash.as_str(), &s.device));
    for (key, value) in state_fields(&state, &headers, sign_in) {
        body[key] = value;
    }
    let resp = axum::Json(body).into_response();
    match &session {
        Some(s) => with_refresh(resp, state.port, s),
        None => resp,
    }
}

pub fn login_password(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    let body = body.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::payload_too_large()
        } else {
            ApiError::bad_request("Could not read the request body.")
        }
    })?;
    let value: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|_| ApiError::bad_request("The body must be a JSON object."))?;
    let password = value
        .get("password")
        .and_then(|p| p.as_str())
        .ok_or_else(|| ApiError::bad_request("\"password\" must be a string."))?;
    if password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(ApiError::bad_request(
            "\"password\" must be at most 1024 characters.",
        ));
    }
    Ok(password.to_string())
}

pub(crate) async fn login(
    State(state): State<AuthState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let replaced = cookie_value(&headers, state.port).map(|v| sha256_hex(&v));
    let name = device_name(user_agent(&headers));
    let password = match login_password(body) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let hash = match state.password_hash().await {
        Ok(Some(h)) => h,
        Ok(None) => return ApiError::no_password().into_response(),
        Err(e) => return e.into_response(),
    };

    {
        let mut limiter = state.login_limiter.lock().await;
        if limiter.locked_until > state.config.clock.now() {
            return ApiError::too_many_attempts().into_response();
        }
        let matches = tokio::task::spawn_blocking(move || verify_password(&hash, &password))
            .await
            .unwrap_or(false);
        if !matches {
            limiter.failures += 1;
            if limiter.failures >= MAX_FAILURES {
                limiter.failures = 0;
                limiter.locked_until = state.config.clock.now() + LOCK_SECS;
            }
            return ApiError::wrong_password().into_response();
        }
        limiter.failures = 0;
    }

    let value = random_secret();
    let id_hash = sha256_hex(&value);
    let now = state.config.clock.now();
    let (row_id, old_id) = (id_hash.clone(), replaced.clone());
    let saved = state
        .db
        .call(move |c| {
            c.execute("DELETE FROM login_sessions WHERE expires_at <= ?1", [now])?;
            if let Some(old) = old_id {
                c.execute("DELETE FROM login_sessions WHERE id_hash = ?1", [old])?;
            }
            c.execute(
                "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id, name,
                                             created_at, last_used_at, unlock_failures)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?3, ?3, 0)",
                params![row_id, now + SESSION_SECS, now, new_hex_id(), name],
            )
        })
        .await;
    if let Err(e) = saved {
        return state.internal("save sign-in", e).into_response();
    }
    if let Some(old) = &replaced {
        state.locks.remove(old);
    }
    state.locks.start(&id_hash, now);
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        set_cookie(state.port, &value, SESSION_SECS),
    );
    resp
}

pub(crate) async fn logout(State(state): State<AuthState>, req: Request) -> Response {
    let Some(Auth::Cookie { id_hash }) = req.extensions().get::<Auth>().cloned() else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let key = id_hash.clone();
    let deleted = state
        .db
        .call(move |c| c.execute("DELETE FROM login_sessions WHERE id_hash = ?1", [key]))
        .await;
    if let Err(e) = deleted {
        return state.internal("end sign-in", e).into_response();
    }
    state.locks.remove(&id_hash);
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut()
        .insert(header::SET_COOKIE, cleared_cookie(state.port));
    resp
}
