//! The lock on browser sign-ins (PRD-27). Each sign-in is a device: a row of `login_sessions`
//! with a random `device_id` and a name taken from its browser's User-Agent.
//!
//! A device is locked when the core has no record of it in [`Locks`] (so every device is locked
//! after the core starts), when it was locked by hand (`POST /api/lock`), or when its browser
//! reported no use (`POST /api/activity`) for [`LOCK_AFTER_SECS`]. Only the core's clock counts.
//! While locked, the gate refuses every `/api/*` request of its cookie with `423 LOCKED`, except
//! those [`allowed_while_locked`]. The CLI's token is never locked. The lock lives in memory
//! only (ADR-27-1); the count of wrong passwords on the lock screen is in `login_sessions`.

pub(crate) mod device;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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
    Auth, LOGIN_PATH, LOGOUT_PATH, STATE_PATH, cleared_cookie, login_password, verify_password,
};
use crate::error::ApiError;
use crate::server::AppState;

#[cfg(test)]
mod tests;

pub const ACTIVITY_PATH: &str = "/api/activity";
pub const LOCK_PATH: &str = "/api/lock";
pub const UNLOCK_PATH: &str = "/api/unlock";
/// Routed by PRD27-S2; allowed while locked from now on.
pub const UNLOCK_PASSKEY_OPTIONS_PATH: &str = "/api/unlock/passkey/options";
/// Routed by PRD27-S2; allowed while locked from now on.
pub const UNLOCK_PASSKEY_PATH: &str = "/api/unlock/passkey";

/// How long a browser may go without reporting use before it is locked: 5 minutes.
pub const LOCK_AFTER_SECS: i64 = 5 * 60;
/// `last_used_at` is written at most this often per device.
pub const LAST_USED_EVERY_SECS: i64 = 60;
/// For how long after signing in a device may get a passkey without the password again.
pub const PASSKEY_SETUP_SECS: i64 = 60;
/// Wrong passwords in a row on the lock screen that end the sign-in.
pub const MAX_UNLOCK_FAILURES: i64 = 5;

/// The requests a locked device may still make: reading the state, signing in and out, and
/// locking and unlocking.
pub(crate) fn allowed_while_locked(method: &Method, path: &str) -> bool {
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

/// One device's lock.
struct Entry {
    /// Unix seconds of the last use the browser reported (or of the sign-in or unlock).
    last_activity: i64,
    /// Locked by hand, until the next unlock.
    manual_locked: bool,
}

/// The lock of every device, by `id_hash`, in memory only: empty when the core starts, so every
/// device starts locked. Every lock, unlock and removal adds one to a counter that event
/// sockets watch.
pub(crate) struct Locks {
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

    /// A sign-in: unlocked, used now. No socket has it yet, so no one is told.
    pub(crate) fn start(&self, id_hash: &str, now: i64) {
        self.entries().insert(
            id_hash.to_string(),
            Entry {
                last_activity: now,
                manual_locked: false,
            },
        );
    }

    /// Use reported: `last_activity = now`, when there is a record. Not told to the sockets:
    /// they compute the time again when they next wake.
    pub(crate) fn touch(&self, id_hash: &str, now: i64) {
        if let Some(entry) = self.entries().get_mut(id_hash) {
            entry.last_activity = now;
        }
    }

    /// Locked by hand, when there is a record (without one it is locked already).
    pub(crate) fn lock(&self, id_hash: &str) {
        if let Some(entry) = self.entries().get_mut(id_hash) {
            entry.manual_locked = true;
        }
        self.notify();
    }

    /// Unlocked and used now; the record is made when missing.
    pub(crate) fn unlock(&self, id_hash: &str, now: i64) {
        self.entries().insert(
            id_hash.to_string(),
            Entry {
                last_activity: now,
                manual_locked: false,
            },
        );
        self.notify();
    }

    /// The sign-in is gone.
    pub(crate) fn remove(&self, id_hash: &str) {
        self.entries().remove(id_hash);
        self.notify();
    }

    pub(crate) fn is_locked(&self, id_hash: &str, now: i64, lock_after: i64) -> bool {
        self.entries()
            .get(id_hash)
            .is_none_or(|e| e.manual_locked || now - e.last_activity >= lock_after)
    }

    /// When the device locks unless it is used again: `last_activity + lock_after`. `None`
    /// when it has no record or was locked by hand.
    pub(crate) fn deadline(&self, id_hash: &str, lock_after: i64) -> Option<i64> {
        self.entries()
            .get(id_hash)
            .filter(|e| !e.manual_locked)
            .map(|e| e.last_activity + lock_after)
    }

    /// Changes every time a device is locked, unlocked or removed.
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

impl AppState {
    /// How long a browser may go unused before it locks: [`LOCK_AFTER_SECS`], or the test hook.
    pub(crate) fn lock_after_secs(&self) -> i64 {
        self.config.hooks.lock_after_secs()
    }
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(ACTIVITY_PATH, post(activity))
        .route(LOCK_PATH, post(lock))
        .route(UNLOCK_PATH, post(unlock))
}

/// The `id_hash` of a request signed in with a cookie, or the `403 BROWSER_ONLY` to send.
pub(crate) fn browser_sign_in(auth: Option<Extension<Auth>>) -> Result<String, Response> {
    match auth {
        Some(Extension(Auth::Cookie { id_hash })) => Ok(id_hash),
        Some(Extension(Auth::Bearer)) | None => Err(ApiError::browser_only().into_response()),
    }
}

/// `POST /api/activity`: the browser was used. The gate has refused it when locked.
async fn activity(State(state): State<Arc<AppState>>, auth: Option<Extension<Auth>>) -> Response {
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

/// `POST /api/lock`: locks this device now (already locked: the same).
async fn lock(State(state): State<Arc<AppState>>, auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(id_hash) => {
            state.locks.lock(&id_hash);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(resp) => resp,
    }
}

/// `POST /api/unlock` with `{"password": "..."}`. Checked and counted when not locked too: the
/// page may lock a little before the core does, and no password may count as right then.
async fn unlock(
    State(state): State<Arc<AppState>>,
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

/// What a right password does besides resetting the count.
pub(crate) enum OnMatch {
    /// Unlocks the device (`POST /api/unlock`).
    Unlock,
    /// Leaves the lock as it is (the password asked before adding a passkey).
    KeepLock,
}

/// Step 1 of a password check: the count after this attempt, or why there is none.
enum Counted {
    Gone,
    /// The count had reached the limit already: the sign-in was deleted.
    SignedOut,
    Now(i64),
}

impl AppState {
    /// I5 steps 1-4 for the sign-in `id_hash`: counts the attempt, then compares `password`.
    /// `Ok(())` on a match (the count is back to 0; with `OnMatch::Unlock` the lock is also
    /// cleared as in step 3). `Err` is the whole response to send: 401 WRONG_PASSWORD,
    /// 401 UNLOCK_SIGNED_OUT (cookie cleared), 401 UNAUTHORIZED or 500.
    ///
    /// The attempt is counted (and committed) before the password is compared, so attempts
    /// sent at the same time, and a count that cannot be written, end in a refusal.
    pub(crate) async fn record_unlock_failure(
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
            // Setting the password ends every sign-in.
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

    /// I5 step 3 alone (S2's passkey unlock): in one transaction checks the sign-in is still
    /// there, sets unlock_failures = 0 and last_used_at = now; after the commit clears the lock
    /// in `Locks`. `Err`: 401 UNAUTHORIZED or 500.
    pub(crate) async fn finish_unlock(&self, id_hash: &str) -> Result<(), Response> {
        let now = self.config.clock.now();
        self.reset_unlock_failures(id_hash, Some(now)).await?;
        self.locks.unlock(id_hash, now);
        Ok(())
    }

    /// Sets the count back to 0 (and `last_used_at` to `used_at` when given), if the sign-in
    /// is still there. `Err`: 401 UNAUTHORIZED or 500.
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

    /// 401 UNAUTHORIZED for a sign-in no longer in the database, as the gate answers: the
    /// cookie is cleared and the lock record dropped.
    pub(crate) fn sign_in_gone(&self, id_hash: &str) -> Response {
        self.locks.remove(id_hash);
        let mut resp = ApiError::unauthorized().into_response();
        resp.headers_mut()
            .insert(header::SET_COOKIE, cleared_cookie(self.port));
        resp
    }

    /// 401 UNLOCK_SIGNED_OUT once the sign-in was deleted for wrong passwords: the cookie is
    /// cleared and the lock record dropped (which closes its event sockets).
    fn unlock_signed_out(&self, id_hash: &str) -> Response {
        self.locks.remove(id_hash);
        let mut resp = ApiError::unlock_signed_out().into_response();
        resp.headers_mut()
            .insert(header::SET_COOKIE, cleared_cookie(self.port));
        resp
    }
}

/// What `login_sessions` holds about a device, besides its expiry.
#[derive(Debug, Clone)]
pub(crate) struct Device {
    /// `device_id`; `None` only for a row written without one (never by the core).
    pub(crate) id: Option<String>,
    pub(crate) name: String,
    pub(crate) created_at: i64,
    /// Whether it has a passkey (`passkey_id` is set).
    pub(crate) passkey: bool,
}

/// The request's User-Agent; empty when there is none (or it is not text).
pub(crate) fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// Reads the device of the sign-in `id_hash`, which must exist. A row without a name (signed in
/// before devices had names) gets one from `user_agent`, written back.
pub(crate) fn read_device(
    c: &Connection,
    id_hash: &str,
    user_agent: &str,
) -> rusqlite::Result<Device> {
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

/// `GET /api/auth/state`'s `locked`, `lockAfterSecs` and `device`, for the sign-in `id_hash`
/// with `device` (`None`: not signed in).
pub(crate) fn state_fields(
    state: &AppState,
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
