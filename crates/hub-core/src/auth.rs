//! The web app password, browser sign-ins and the CLI token.
//!
//! - The password is stored as an Argon2id hash (default parameters) in `auth`.
//! - A sign-in is a random 32-byte ID in the cookie `alweice_session_<port>`; the database keeps
//!   only its SHA-256 in `login_sessions`, with `expires_at = last use + 30 days`. Every request
//!   with the cookie reads the database; the expiry moves at most once a minute, and the cookie's
//!   `Max-Age` is sent again when it does.
//! - Wrong passwords: all sign-ins run one at a time; after 5 wrong ones in a row every sign-in
//!   is refused for 60 s without checking the password. The count lives in memory.
//! - The CLI sends `Authorization: Bearer <token>`, the token this run wrote to the `token` file.
//! - Until a password is set, browsers get nothing: every `/api/*` request except `auth/state`
//!   and `auth/login` gets `NO_PASSWORD`, unless it carries this run's token. The password is
//!   only for signing in browsers; the token file is readable by its owner alone, so the CLI
//!   works with or without a password.

use std::sync::Arc;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::API_VERSION;
use crate::error::ApiError;
use crate::guard::is_api_path;
use crate::ids::new_hex_id;
use crate::lock::device::device_name;
use crate::lock::{Device, allowed_while_locked, read_device, state_fields, user_agent};
use crate::server::AppState;
use crate::startup::random_secret;

pub const STATE_PATH: &str = "/api/auth/state";
pub const LOGIN_PATH: &str = "/api/auth/login";
pub const LOGOUT_PATH: &str = "/api/auth/logout";

pub const MIN_PASSWORD_CHARS: usize = 8;
pub const MAX_PASSWORD_CHARS: usize = 1024;

/// 30 days.
pub const SESSION_SECS: i64 = 30 * 24 * 60 * 60;
/// The expiry is written at most this often per sign-in.
pub const EXTEND_EVERY_SECS: i64 = 60;
pub const MAX_FAILURES: u32 = 5;
pub const LOCK_SECS: i64 = 60;

/// `password set`'s checks on the two entries, in this order.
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

/// Stores the password's hash and ends every sign-in, in one transaction.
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

pub(crate) fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

pub(crate) fn sha256_hex(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Compares without stopping at the first difference.
pub(crate) fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Consecutive wrong passwords and the lock they cause.
#[derive(Default)]
pub(crate) struct LoginLimiter {
    failures: u32,
    locked_until: i64,
}

/// How the request proved who it is.
#[derive(Clone, Debug)]
pub(crate) enum Auth {
    Bearer,
    Cookie { id_hash: String },
}

/// The header another hub adds to a browser's request it forwards here. Anyone can add it, so it
/// only keeps a script that copies the web app's requests from using a browser-only route with the
/// token; a program that can read the token file can do the same on this machine without the hub.
pub(crate) const VIA_HEADER: &str = "x-alweice-via";
pub(crate) const VIA_BROWSER: &str = "browser";

/// Whether the request is a browser's (its cookie), or one another hub forwarded for a browser
/// (the token and exactly one `x-alweice-via: browser`).
pub(crate) fn allow_browser(auth: Option<&Auth>, headers: &HeaderMap) -> Result<(), ApiError> {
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

pub(crate) fn cookie_name(port: u16) -> String {
    format!("alweice_session_{port}")
}

/// The `Set-Cookie` that removes the sign-in cookie from the browser.
pub(crate) fn cleared_cookie(port: u16) -> HeaderValue {
    set_cookie(port, "", 0)
}

fn set_cookie(port: u16, value: &str, max_age: i64) -> HeaderValue {
    let v = format!(
        "{}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}",
        cookie_name(port)
    );
    HeaderValue::from_str(&v).expect("cookie values are base64url")
}

/// The value of this core's sign-in cookie, from every `Cookie` header.
fn cookie_value(headers: &HeaderMap, port: u16) -> Option<String> {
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

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

/// A valid sign-in from the cookie.
struct Session {
    id_hash: String,
    /// Its device (a missing name already filled in).
    device: Device,
    /// The value to send back in `Set-Cookie` when the expiry moved.
    refreshed_cookie: Option<String>,
}

impl AppState {
    pub(crate) async fn password_hash(&self) -> Result<Option<String>, ApiError> {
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

    /// Whether the sign-in with this `id_hash` is still valid now. Only reads: an expired one
    /// is not removed, a valid one not extended (the event socket's recheck, DESIGN-05 K25).
    /// `Err` holds why the database could not be read.
    pub(crate) async fn sign_in_alive(&self, id_hash: &str) -> Result<bool, String> {
        let now = self.config.clock.now();
        let key = id_hash.to_string();
        let row = self.db.call(move |c| sign_in_row(c, &key)).await?;
        Ok(row.is_some_and(|(expires_at, _)| expires_at > now))
    }

    /// Looks the cookie up (never cached): expired → removed and `None`; due → extended.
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

/// `expires_at` and `extended_at` of a sign-in, by its `id_hash`.
fn sign_in_row(c: &Connection, id_hash: &str) -> rusqlite::Result<Option<(i64, i64)>> {
    c.query_row(
        "SELECT expires_at, extended_at FROM login_sessions WHERE id_hash = ?1",
        [id_hash],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// Adds the refreshed cookie unless the handler set one itself.
fn with_refresh(mut resp: Response, port: u16, session: &Session) -> Response {
    if let Some(value) = &session.refreshed_cookie
        && !resp.headers().contains_key(header::SET_COOKIE)
    {
        resp.headers_mut()
            .insert(header::SET_COOKIE, set_cookie(port, value, SESSION_SECS));
    }
    resp
}

/// Runs after the body limit and before the routes: `/api/*` needs either this run's token, or
/// a password to exist and a valid sign-in cookie.
pub(crate) async fn gate(
    State(state): State<Arc<AppState>>,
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
    match state.session(req.headers()).await {
        Err(e) => e.into_response(),
        Ok(None) => {
            let mut resp = ApiError::unauthorized().into_response();
            // A cookie that no longer signs in is of no use to the browser.
            if let Some(value) = cookie_value(req.headers(), state.port) {
                // Its lock too (the password set again, or expired).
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
                let resp = ApiError::locked().into_response();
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

/// `GET /api/auth/state`. `signedIn` looks at the cookie only. Answered while locked too, and
/// it is not use: it does not keep the device unlocked.
pub(crate) async fn state(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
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

/// The `password` field of a login body, or the 4xx to send.
pub(crate) fn login_password(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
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

/// `POST /api/auth/login` with `{"password": "..."}`.
pub(crate) async fn login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    // Signing in again replaces the sign-in this browser already had.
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
        // One sign-in at a time: check the lock, compare, update the count.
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

/// `POST /api/auth/logout`: ends the cookie's sign-in. With the token it does nothing.
pub(crate) async fn logout(State(state): State<Arc<AppState>>, req: Request) -> Response {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_password_checks_in_order() {
        assert_eq!(
            check_new_password("abcdefgh", "abcdefgi"),
            Err("Passwords don't match.")
        );
        assert_eq!(
            check_new_password("abcdefg", "abcdefg"),
            Err("Password must be at least 8 characters.")
        );
        let long = "a".repeat(1025);
        assert_eq!(
            check_new_password(&long, &long),
            Err("Password must be at most 1024 characters.")
        );
        let max = "a".repeat(1024);
        assert_eq!(check_new_password(&max, &max), Ok(()));
        assert_eq!(check_new_password("abcdefgh", "abcdefgh"), Ok(()));
    }

    #[test]
    fn length_counts_characters_not_bytes() {
        // 8 characters, 24 bytes.
        let pw = "密碼密碼密碼密碼";
        assert_eq!(check_new_password(pw, pw), Ok(()));
        let pw = "密碼密碼密碼密";
        assert!(check_new_password(pw, pw).is_err());
        let long = "密".repeat(1024);
        assert_eq!(check_new_password(&long, &long), Ok(()));
    }

    #[test]
    fn hash_and_verify() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = crate::store::open(dir.path()).unwrap();
        set_password(&mut conn, "correct horse").unwrap();
        let hash: String = conn
            .query_row("SELECT password_hash FROM auth", [], |r| r.get(0))
            .unwrap();
        assert!(hash.starts_with("$argon2id$"), "{hash}");
        assert!(!hash.contains("correct horse"));
        assert!(verify_password(&hash, "correct horse"));
        assert!(!verify_password(&hash, "correct horsf"));
        assert!(!verify_password("not a hash", "correct horse"));
    }

    #[test]
    fn set_password_replaces_and_ends_sign_ins() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = crate::store::open(dir.path()).unwrap();
        set_password(&mut conn, "first password").unwrap();
        conn.execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at) VALUES ('x', 1, 1)",
            [],
        )
        .unwrap();
        set_password(&mut conn, "second password").unwrap();
        let (rows, sessions): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM auth), (SELECT COUNT(*) FROM login_sessions)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((rows, sessions), (1, 0));
    }

    #[test]
    fn cookie_parsing() {
        let mut h = HeaderMap::new();
        h.append(
            header::COOKIE,
            "a=1; alweice_session_7802=no".parse().unwrap(),
        );
        h.append(
            header::COOKIE,
            "alweice_session_7801=yes; b=2".parse().unwrap(),
        );
        assert_eq!(cookie_value(&h, 7801).as_deref(), Some("yes"));
        assert_eq!(cookie_value(&h, 7802).as_deref(), Some("no"));
        assert_eq!(cookie_value(&h, 7803), None);
        let mut empty = HeaderMap::new();
        empty.append(header::COOKIE, "alweice_session_7801=".parse().unwrap());
        assert_eq!(cookie_value(&empty, 7801), None);
    }

    #[test]
    fn bearer_parsing() {
        let mut h = HeaderMap::new();
        assert_eq!(bearer(&h), None);
        h.insert(header::AUTHORIZATION, "Bearer abc".parse().unwrap());
        assert_eq!(bearer(&h), Some("abc"));
        h.insert(header::AUTHORIZATION, "Basic abc".parse().unwrap());
        assert_eq!(bearer(&h), None);
    }

    #[test]
    fn secret_comparison() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
    }

    #[test]
    fn hashes_are_sha256_hex() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
