pub mod device;

use std::collections::HashMap;
use std::sync::Mutex;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use tokio::sync::watch;

use self::device::{device_name, passkey_origin};
use crate::auth::{
    Auth, AuthState, LOGIN_PATH, LOGOUT_PATH, STATE_PATH, cleared_cookie, login_password,
    verify_password,
};
use crate::error::ApiError;

#[cfg(test)]
mod tests;

pub const ACTIVITY_PATH: &str = "/api/activity";
pub const LOCK_PATH: &str = "/api/lock";
pub const UNLOCK_PATH: &str = "/api/unlock";
pub const UNLOCK_PASSKEY_OPTIONS_PATH: &str = "/api/unlock/passkey/options";
pub const UNLOCK_PASSKEY_PATH: &str = "/api/unlock/passkey";

pub const LOCK_AFTER_SECS: i64 = 5 * 60;
pub const LAST_USED_EVERY_SECS: i64 = 60;
pub const PASSKEY_SETUP_SECS: i64 = 60;
pub const MAX_UNLOCK_FAILURES: i64 = 5;

pub fn allowed_while_locked(method: &Method, path: &str) -> bool {
    let allowed: &[(Method, &str)] = &[
        (Method::GET, STATE_PATH),
        (Method::POST, LOGIN_PATH),
        (Method::POST, LOGOUT_PATH),
        (Method::POST, LOCK_PATH),
        (Method::POST, UNLOCK_PATH),
        (Method::POST, UNLOCK_PASSKEY_OPTIONS_PATH),
        (Method::POST, UNLOCK_PASSKEY_PATH),
    ];
    allowed.iter().any(|(m, p)| m == method && *p == path)
}

struct Entry {
    last_activity: i64,
    manual_locked: bool,
}

pub struct Locks {
    entries: Mutex<HashMap<String, Entry>>,
    changes: watch::Sender<u64>,
}

impl Default for Locks {
    fn default() -> Locks {
        Locks {
            entries: Mutex::default(),
            changes: watch::Sender::new(0),
        }
    }
}

impl Locks {
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn notify(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub fn start(&self, id_hash: &str, now: i64) {
        self.entries().insert(
            id_hash.to_string(),
            Entry {
                last_activity: now,
                manual_locked: false,
            },
        );
    }

    pub fn touch(&self, id_hash: &str, now: i64) {
        if let Some(entry) = self.entries().get_mut(id_hash) {
            entry.last_activity = now;
        }
    }

    pub fn lock(&self, id_hash: &str) {
        if let Some(entry) = self.entries().get_mut(id_hash) {
            entry.manual_locked = true;
        }
        self.notify();
    }

    pub fn unlock(&self, id_hash: &str, now: i64) {
        self.entries().insert(
            id_hash.to_string(),
            Entry {
                last_activity: now,
                manual_locked: false,
            },
        );
        self.notify();
    }

    pub fn remove(&self, id_hash: &str) {
        self.entries().remove(id_hash);
        self.notify();
    }

    pub fn is_locked(&self, id_hash: &str, now: i64, lock_after: i64) -> bool {
        self.entries()
            .get(id_hash)
            .is_none_or(|e| e.manual_locked || now - e.last_activity >= lock_after)
    }

    pub fn deadline(&self, id_hash: &str, lock_after: i64) -> Option<i64> {
        self.entries()
            .get(id_hash)
            .filter(|e| !e.manual_locked)
            .map(|e| e.last_activity + lock_after)
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

impl AuthState {
    pub fn lock_after_secs(&self) -> i64 {
        self.hooks.lock_after_secs()
    }
}

pub fn routes(state: AuthState) -> Router {
    Router::new()
        .route(ACTIVITY_PATH, post(activity))
        .route(LOCK_PATH, post(lock))
        .route(UNLOCK_PATH, post(unlock))
        .with_state(state)
}

pub fn browser_sign_in(auth: Option<Extension<Auth>>) -> Result<String, Response> {
    match auth {
        Some(Extension(Auth::Cookie { id_hash })) => Ok(id_hash),
        Some(Extension(Auth::Bearer)) | None => Err(ApiError::browser_only().into_response()),
    }
}

async fn activity(State(state): State<AuthState>, auth: Option<Extension<Auth>>) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let now = state.config.clock.now();
    state.locks.touch(&id_hash, now);
    let written = state
        .db
        .call(move |c| {
            c.execute(
                "UPDATE login_sessions SET last_used_at = ?1
                 WHERE id_hash = ?2 AND (last_used_at IS NULL OR last_used_at <= ?1 - ?3)",
                params![now, id_hash, LAST_USED_EVERY_SECS],
            )
        })
        .await;
    match written {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.internal("note device use", e).into_response(),
    }
}

async fn lock(State(state): State<AuthState>, auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(id_hash) => {
            state.locks.lock(&id_hash);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(resp) => resp,
    }
}

async fn unlock(
    State(state): State<AuthState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let password = match login_password(body) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    match state
        .record_unlock_failure(&id_hash, password, OnMatch::Unlock)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(resp) => resp,
    }
}

pub enum OnMatch {
    Unlock,
    KeepLock,
}

enum Counted {
    Gone,
    SignedOut,
    Now(i64),
}

impl AuthState {
    pub async fn record_unlock_failure(
        &self,
        id_hash: &str,
        password: String,
        on_match: OnMatch,
    ) -> Result<(), Response> {
        let key = id_hash.to_string();
        let counted = self
            .db
            .call(move |c| {
                let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let failures: Option<i64> = tx
                    .query_row(
                        "SELECT unlock_failures FROM login_sessions WHERE id_hash = ?1",
                        [&key],
                        |r| r.get(0),
                    )
                    .optional()?;
                let counted = match failures {
                    None => Counted::Gone,
                    Some(n) if n >= MAX_UNLOCK_FAILURES => {
                        tx.execute("DELETE FROM login_sessions WHERE id_hash = ?1", [&key])?;
                        Counted::SignedOut
                    }
                    Some(n) => {
                        tx.execute(
                            "UPDATE login_sessions SET unlock_failures = ?1 WHERE id_hash = ?2",
                            params![n + 1, key],
                        )?;
                        Counted::Now(n + 1)
                    }
                };
                tx.commit()?;
                Ok(counted)
            })
            .await
            .map_err(|e| self.internal("count an unlock", e).into_response())?;
        let failures = match counted {
            Counted::Gone => return Err(self.sign_in_gone(id_hash)),
            Counted::SignedOut => return Err(self.unlock_signed_out(id_hash)),
            Counted::Now(n) => n,
        };

        let hash = match self.password_hash().await {
            Ok(Some(hash)) => hash,
            Ok(None) => return Err(self.sign_in_gone(id_hash)),
            Err(e) => return Err(e.into_response()),
        };
        let matches = tokio::task::spawn_blocking(move || verify_password(&hash, &password))
            .await
            .unwrap_or(false);

        if matches {
            return match on_match {
                OnMatch::Unlock => self.finish_unlock(id_hash).await,
                OnMatch::KeepLock => self.reset_unlock_failures(id_hash, None).await,
            };
        }
        if failures < MAX_UNLOCK_FAILURES {
            let left = MAX_UNLOCK_FAILURES - failures;
            let message = if left == 1 {
                "Wrong password. 1 attempt left.".to_string()
            } else {
                format!("Wrong password. {left} attempts left.")
            };
            let error = ApiError::new(StatusCode::UNAUTHORIZED, "WRONG_PASSWORD", message);
            return Err(error.into_response());
        }
        let key = id_hash.to_string();
        let deleted = self
            .db
            .call(move |c| c.execute("DELETE FROM login_sessions WHERE id_hash = ?1", [key]))
            .await;
        if let Err(e) = deleted {
            return Err(self.internal("end a sign-in", e).into_response());
        }
        Err(self.unlock_signed_out(id_hash))
    }

    pub async fn finish_unlock(&self, id_hash: &str) -> Result<(), Response> {
        let now = self.config.clock.now();
        self.reset_unlock_failures(id_hash, Some(now)).await?;
        self.locks.unlock(id_hash, now);
        Ok(())
    }

    async fn reset_unlock_failures(
        &self,
        id_hash: &str,
        used_at: Option<i64>,
    ) -> Result<(), Response> {
        let key = id_hash.to_string();
        let found = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let n = tx.execute(
                    "UPDATE login_sessions
                     SET unlock_failures = 0, last_used_at = coalesce(?1, last_used_at)
                     WHERE id_hash = ?2",
                    params![used_at, key],
                )?;
                tx.commit()?;
                Ok(n > 0)
            })
            .await
            .map_err(|e| self.internal("reset the unlock count", e).into_response())?;
        if found {
            Ok(())
        } else {
            Err(self.sign_in_gone(id_hash))
        }
    }

    pub fn sign_in_gone(&self, id_hash: &str) -> Response {
        self.locks.remove(id_hash);
        let mut resp = ApiError::unauthorized().into_response();
        resp.headers_mut()
            .insert(header::SET_COOKIE, cleared_cookie(self.port));
        resp
    }

    fn unlock_signed_out(&self, id_hash: &str) -> Response {
        self.locks.remove(id_hash);
        let mut resp = ApiError::unlock_signed_out().into_response();
        resp.headers_mut()
            .insert(header::SET_COOKIE, cleared_cookie(self.port));
        resp
    }
}

#[derive(Debug, Clone)]
pub struct Device {
    pub id: Option<String>,
    pub name: String,
    pub created_at: i64,
    pub passkey: bool,
}

pub fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// Rows saved before devices had names lack one: it comes from `user_agent`, written back.
pub fn read_device(c: &Connection, id_hash: &str, user_agent: &str) -> rusqlite::Result<Device> {
    let (id, name, created_at, passkey): (Option<String>, Option<String>, i64, bool) = c
        .query_row(
            "SELECT device_id, name, created_at, passkey_id IS NOT NULL
             FROM login_sessions WHERE id_hash = ?1",
            [id_hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    let name = match name {
        Some(name) => name,
        None => {
            let name = device_name(user_agent);
            c.execute(
                "UPDATE login_sessions SET name = ?1 WHERE id_hash = ?2 AND name IS NULL",
                params![name, id_hash],
            )?;
            name
        }
    };
    Ok(Device {
        id,
        name,
        created_at,
        passkey,
    })
}

pub fn state_fields(
    state: &AuthState,
    headers: &HeaderMap,
    sign_in: Option<(&str, &Device)>,
) -> [(&'static str, Value); 3] {
    let lock_after = state.lock_after_secs();
    let now = state.config.clock.now();
    let (locked, device) = match sign_in {
        None => (Value::Null, Value::Null),
        Some((id_hash, device)) => {
            let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
            let passkey = passkey_origin(host, state.port, &state.config.proxy_origins);
            (
                json!(state.locks.is_locked(id_hash, now, lock_after)),
                json!({
                    "id": device.id,
                    "name": device.name,
                    "passkey": device.passkey,
                    "passkeyAvailable": passkey.available(),
                    "passkeySetupFree": now - device.created_at <= PASSKEY_SETUP_SECS,
                }),
            )
        }
    };
    [
        ("locked", locked),
        ("lockAfterSecs", json!(lock_after)),
        ("device", device),
    ]
}
