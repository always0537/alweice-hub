//! Passkeys ("fingerprint unlock", PRD-27): a signed-in browser registers one passkey for its
//! device, kept on its row of `login_sessions` (one per device; it goes with the sign-in), and
//! unlocks the device with it. A failed passkey unlock is not counted with the wrong passwords:
//! the device limits its own attempts.
//!
//! Every exchange starts with a challenge: 32 random bytes, kept in memory for the sign-in,
//! valid for [`CHALLENGE_SECS`] and once. The origin and rpId are those of the address the
//! request came to (`passkey_origin`); `127.0.0.1`, `http://` proxies and proxies at an IP
//! address cannot have passkeys. The checks themselves are in `webauthn`. Only browsers may use
//! these routes: the CLI's token gets `403 BROWSER_ONLY`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::auth::{Auth, MAX_PASSWORD_CHARS};
use crate::body;
use crate::error::ApiError;
use crate::lock::device::{PasskeyOrigin, passkey_origin};
use crate::lock::{
    OnMatch, PASSKEY_SETUP_SECS, UNLOCK_PASSKEY_OPTIONS_PATH, UNLOCK_PASSKEY_PATH, browser_sign_in,
    read_device, user_agent,
};
use crate::server::AppState;
use crate::startup::random_secret;
use crate::webauthn::{self, PasskeyError};

pub const REGISTER_OPTIONS_PATH: &str = "/api/passkey/register/options";
pub const REGISTER_PATH: &str = "/api/passkey/register";

/// How long a challenge is valid, in seconds.
pub const CHALLENGE_SECS: i64 = 120;
/// The `timeout` the browser is given, in milliseconds.
const TIMEOUT_MS: i64 = CHALLENGE_SECS * 1000;
/// `rp.name` of a registration.
const RP_NAME: &str = "Alweice Hub";

/// What a challenge was given out for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Register,
    Unlock,
}

/// One challenge given out.
struct Challenge {
    bytes: Vec<u8>,
    purpose: Purpose,
    /// Unix seconds; valid while the core's clock is before it.
    expires_at: i64,
}

/// How many challenges replaced or used are remembered per sign-in, at most.
const SPENT_KEPT: usize = 8;

/// One sign-in's challenges: the valid one, and those given out in the last
/// [`CHALLENGE_SECS`] that were replaced or used since (so an answer to one of them is told
/// apart from an answer to a challenge never given out).
#[derive(Default)]
struct Slot {
    current: Option<Challenge>,
    spent: Vec<Challenge>,
}

/// The passkey challenges of each sign-in, by `id_hash`, in memory only: empty when the core
/// starts. A sign-in has at most one valid challenge; a new one replaces it.
#[derive(Default)]
pub(crate) struct Challenges(Mutex<HashMap<String, Slot>>);

impl Challenges {
    /// The map with every expired challenge (and empty sign-in) dropped.
    fn entries(&self, now: i64) -> std::sync::MutexGuard<'_, HashMap<String, Slot>> {
        let mut entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
        entries.retain(|_, slot| {
            slot.current.take_if(|c| now >= c.expires_at);
            slot.spent.retain(|c| now < c.expires_at);
            slot.current.is_some() || !slot.spent.is_empty()
        });
        entries
    }

    /// A new challenge for `id_hash`, in base64url; it replaces the one before.
    fn issue(&self, id_hash: &str, purpose: Purpose, now: i64) -> String {
        let text = random_secret();
        let bytes = webauthn::base64url(&text).expect("random_secret is base64url");
        let mut entries = self.entries(now);
        let slot = entries.entry(id_hash.to_string()).or_default();
        let fresh = Challenge {
            bytes,
            purpose,
            expires_at: now + CHALLENGE_SECS,
        };
        if let Some(old) = slot.current.replace(fresh) {
            slot.spend(old);
        }
        text
    }

    /// Takes the challenge of `id_hash` away (it is used up whatever comes next) and returns
    /// it when it is valid for `purpose`. `answered` is the challenge the browser says it
    /// answered, when it could be read: an answer to one replaced or used already gets `None`
    /// too. `None` is `PASSKEY_EXPIRED`.
    fn take(
        &self,
        id_hash: &str,
        purpose: Purpose,
        answered: Option<&[u8]>,
        now: i64,
    ) -> Option<Vec<u8>> {
        let mut entries = self.entries(now);
        let slot = entries.get_mut(id_hash)?;
        let current = slot.current.take()?;
        let bytes = current.bytes.clone();
        let valid = current.purpose == purpose;
        slot.spend(current);
        let stale = answered
            .is_some_and(|a| a != bytes.as_slice() && slot.spent.iter().any(|c| c.bytes == a));
        (valid && !stale).then_some(bytes)
    }
}

impl Slot {
    fn spend(&mut self, challenge: Challenge) {
        self.spent.push(challenge);
        if self.spent.len() > SPENT_KEPT {
            self.spent.remove(0);
        }
    }
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(REGISTER_OPTIONS_PATH, post(register_options))
        .route(REGISTER_PATH, post(register))
        .route(UNLOCK_PASSKEY_OPTIONS_PATH, post(unlock_options))
        .route(UNLOCK_PASSKEY_PATH, post(unlock))
}

/// The origin and rpId of the request's address, or the `409 PASSKEY_UNAVAILABLE` to send.
fn address(state: &AppState, headers: &HeaderMap) -> Result<(String, String), Response> {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let message = match passkey_origin(host, state.port, &state.config.proxy_origins) {
        PasskeyOrigin::Yes { origin, rp_id } => return Ok((origin, rp_id)),
        PasskeyOrigin::UseLocalhost => format!(
            "Fingerprint unlock works at http://localhost:{}. Open the Hub there to set it up.",
            state.port
        ),
        PasskeyOrigin::NeedsHttps => "Fingerprint unlock needs an HTTPS address.".to_string(),
        PasskeyOrigin::NeedsHostname => {
            "Fingerprint unlock needs a web address with a name, not an IP address.".to_string()
        }
    };
    Err(ApiError::passkey_unavailable(message).into_response())
}

/// The `password` of a body, when there is one, or the 400 to send.
fn optional_password(body: &Map<String, Value>) -> Result<Option<String>, ApiError> {
    let Some(value) = body.get("password") else {
        return Ok(None);
    };
    let password = value
        .as_str()
        .ok_or_else(|| ApiError::bad_request("\"password\" must be a string."))?;
    if password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(ApiError::bad_request(
            "\"password\" must be at most 1024 characters.",
        ));
    }
    Ok(Some(password.to_string()))
}

/// `device_id` (32 hex characters) as its 16 bytes.
fn device_id_bytes(id: &str) -> Option<Vec<u8>> {
    if id.len() != 32 || !id.is_ascii() {
        return None;
    }
    (0..16)
        .map(|i| u8::from_str_radix(&id[2 * i..2 * i + 2], 16).ok())
        .collect()
}

/// `POST /api/passkey/register/options` with `{}` or `{"password": "..."}`: the options for
/// `navigator.credentials.create()`. Checked in this order: the token (403), the address
/// (409), the password; so an address that cannot have passkeys uses up no guess. A password
/// that is given is always checked, and counted as on the lock screen; without one, only a
/// sign-in of the last [`PASSKEY_SETUP_SECS`] gets the options.
async fn register_options(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let (_, rp_id) = match address(&state, &headers) {
        Ok(address) => address,
        Err(resp) => return resp,
    };
    let password = match body::object(body).and_then(|b| optional_password(&b)) {
        Ok(password) => password,
        Err(e) => return e.into_response(),
    };
    let password_given = password.is_some();
    if let Some(password) = password
        && let Err(resp) = state
            .record_unlock_failure(&id_hash, password, OnMatch::KeepLock)
            .await
    {
        return resp;
    }
    let key = id_hash.clone();
    let agent = user_agent(&headers).to_string();
    let device = state
        .db
        .call(move |c| {
            let found = c
                .query_row(
                    "SELECT 1 FROM login_sessions WHERE id_hash = ?1",
                    [&key],
                    |_| Ok(()),
                )
                .optional()?;
            found.map(|()| read_device(c, &key, &agent)).transpose()
        })
        .await;
    let device = match device {
        Ok(Some(device)) => device,
        // Ended by wrong passwords at the same time, or by the password being set.
        Ok(None) => return state.sign_in_gone(&id_hash),
        Err(e) => return state.internal("read the device", e).into_response(),
    };
    let now = state.config.clock.now();
    if !password_given && now - device.created_at > PASSKEY_SETUP_SECS {
        return ApiError::password_required().into_response();
    }
    let Some(user_id) = device.id.as_deref().and_then(device_id_bytes) else {
        return state
            .internal("register a passkey", "the device has no device_id")
            .into_response();
    };
    let challenge = state
        .passkey_challenges
        .issue(&id_hash, Purpose::Register, now);
    let user_name = format!("Alweice Hub ({})", device.name);
    axum::Json(json!({
        "publicKey": {
            "challenge": challenge,
            "rp": { "id": rp_id, "name": RP_NAME },
            "user": {
                "id": URL_SAFE_NO_PAD.encode(user_id),
                "name": user_name,
                "displayName": user_name,
            },
            "pubKeyCredParams": [
                { "type": "public-key", "alg": webauthn::ES256 },
                { "type": "public-key", "alg": webauthn::RS256 },
            ],
            "authenticatorSelection": {
                "residentKey": "discouraged",
                "userVerification": "required",
            },
            "attestation": "none",
            "timeout": TIMEOUT_MS,
        }
    }))
    .into_response()
}

/// The base64url field `key` of `object`, as bytes.
fn binary(object: &Value, key: &str) -> Option<Vec<u8>> {
    object.get(key)?.as_str().and_then(webauthn::base64url)
}

/// The challenge `clientDataJSON` of the body's credential says it answers, when readable.
fn answered_challenge(body: &Map<String, Value>) -> Option<Vec<u8>> {
    let response = body.get("credential")?.get("response")?;
    let client_data: Value = serde_json::from_slice(&binary(response, "clientDataJSON")?).ok()?;
    client_data
        .get("challenge")?
        .as_str()
        .and_then(webauthn::base64url)
}

/// The parts of a `PublicKeyCredential` sent as JSON (`credential`) that every response has:
/// its raw id and its `response` object. `None` when malformed.
fn credential_parts(body: &Map<String, Value>) -> Option<(Vec<u8>, &Value)> {
    let credential = body.get("credential")?;
    if credential.get("type")?.as_str()? != "public-key" {
        return None;
    }
    let raw_id = binary(credential, "rawId")?;
    if binary(credential, "id")? != raw_id {
        return None;
    }
    let response = credential.get("response").filter(|r| r.is_object())?;
    Some((raw_id, response))
}

/// `POST /api/passkey/register` with `{"credential": {...}}`, the answer of
/// `navigator.credentials.create()`. The challenge is taken (and so used up) before anything
/// is checked. On success the device's passkey is replaced by this one: `204`.
async fn register(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let (origin, rp_id) = match address(&state, &headers) {
        Ok(address) => address,
        Err(resp) => return resp,
    };
    let body = match body::object(body) {
        Ok(body) => body,
        Err(e) => return e.into_response(),
    };
    let now = state.config.clock.now();
    let answered = answered_challenge(&body);
    let Some(challenge) =
        state
            .passkey_challenges
            .take(&id_hash, Purpose::Register, answered.as_deref(), now)
    else {
        return ApiError::passkey_expired().into_response();
    };
    let checked = credential_parts(&body)
        .and_then(|(raw_id, response)| {
            let client_data = binary(response, "clientDataJSON")?;
            let attestation = binary(response, "attestationObject")?;
            Some((raw_id, client_data, attestation))
        })
        .ok_or(PasskeyError::Invalid)
        .and_then(|(raw_id, client_data, attestation)| {
            let registered = webauthn::verify_registration(
                &client_data,
                &attestation,
                &challenge,
                &origin,
                &rp_id,
            )?;
            // The id the browser reports is the one in the authenticator's data.
            if registered.id != raw_id {
                return Err(PasskeyError::Invalid);
            }
            Ok(registered)
        });
    let registered = match checked {
        Ok(registered) => registered,
        Err(PasskeyError::Invalid) => return ApiError::passkey_setup_failed().into_response(),
        Err(PasskeyError::Unsupported) => return ApiError::passkey_unsupported().into_response(),
    };
    let key = id_hash.clone();
    let saved = state
        .db
        .call(move |c| {
            c.execute(
                "UPDATE login_sessions
                 SET passkey_id = ?1, passkey_key = ?2, passkey_alg = ?3, passkey_count = ?4
                 WHERE id_hash = ?5",
                params![
                    registered.id,
                    registered.key,
                    registered.alg,
                    i64::from(registered.count),
                    key
                ],
            )
        })
        .await;
    match saved {
        Ok(0) => state.sign_in_gone(&id_hash),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.internal("save a passkey", e).into_response(),
    }
}

/// The passkey a device registered.
struct Stored {
    id: Vec<u8>,
    key: Vec<u8>,
    alg: i64,
    count: u32,
}

/// The passkey of the sign-in `id_hash` (`None`: it has none), or the response to send: 401
/// when the sign-in is gone, 500.
async fn stored_passkey(state: &AppState, id_hash: &str) -> Result<Option<Stored>, Response> {
    type Row = (Option<Vec<u8>>, Option<Vec<u8>>, Option<i64>, Option<i64>);
    let key = id_hash.to_string();
    let row: Option<Row> = state
        .db
        .call(move |c| {
            c.query_row(
                "SELECT passkey_id, passkey_key, passkey_alg, passkey_count
                 FROM login_sessions WHERE id_hash = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
        })
        .await
        .map_err(|e| state.internal("read a passkey", e).into_response())?;
    let Some(row) = row else {
        return Err(state.sign_in_gone(id_hash));
    };
    Ok(match row {
        (Some(id), Some(key), Some(alg), count) => Some(Stored {
            id,
            key,
            alg,
            // Written from a u32.
            count: count.and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        }),
        _ => None,
    })
}

/// `POST /api/unlock/passkey/options`: the options for `navigator.credentials.get()`, locked
/// or not.
async fn unlock_options(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let passkey = match stored_passkey(&state, &id_hash).await {
        Ok(Some(passkey)) => passkey,
        Ok(None) => return ApiError::no_passkey().into_response(),
        Err(resp) => return resp,
    };
    let (_, rp_id) = match address(&state, &headers) {
        Ok(address) => address,
        Err(resp) => return resp,
    };
    let now = state.config.clock.now();
    let challenge = state
        .passkey_challenges
        .issue(&id_hash, Purpose::Unlock, now);
    axum::Json(json!({
        "publicKey": {
            "challenge": challenge,
            "rpId": rp_id,
            "allowCredentials": [{ "type": "public-key", "id": URL_SAFE_NO_PAD.encode(&passkey.id) }],
            "userVerification": "required",
            "timeout": TIMEOUT_MS,
        }
    }))
    .into_response()
}

/// `POST /api/unlock/passkey` with `{"credential": {...}}`, the answer of
/// `navigator.credentials.get()`. Checked the same whether the device is locked or not; on
/// success the sign count is saved and the device unlocked as by the password (`204`). A
/// failure does not count as a wrong password. `userHandle` is not looked at.
async fn unlock(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let (origin, rp_id) = match address(&state, &headers) {
        Ok(address) => address,
        Err(resp) => return resp,
    };
    let body = match body::object(body) {
        Ok(body) => body,
        Err(e) => return e.into_response(),
    };
    let now = state.config.clock.now();
    let answered = answered_challenge(&body);
    let Some(challenge) =
        state
            .passkey_challenges
            .take(&id_hash, Purpose::Unlock, answered.as_deref(), now)
    else {
        return ApiError::passkey_expired().into_response();
    };
    let parts = credential_parts(&body).and_then(|(raw_id, response)| {
        Some((
            raw_id,
            binary(response, "clientDataJSON")?,
            binary(response, "authenticatorData")?,
            binary(response, "signature")?,
        ))
    });
    let Some((raw_id, client_data, auth_data, signature)) = parts else {
        return ApiError::passkey_unlock_failed().into_response();
    };
    let passkey = match stored_passkey(&state, &id_hash).await {
        Ok(Some(passkey)) => passkey,
        Ok(None) => return ApiError::no_passkey().into_response(),
        Err(resp) => return resp,
    };
    if raw_id != passkey.id {
        return ApiError::passkey_unlock_failed().into_response();
    }
    let count = match webauthn::verify_assertion(
        &client_data,
        &auth_data,
        &signature,
        &challenge,
        &origin,
        &rp_id,
        &passkey.key,
        passkey.alg,
        passkey.count,
    ) {
        Ok(count) => count,
        Err(_) => return ApiError::passkey_unlock_failed().into_response(),
    };
    // Before unlocking; only while the device still has this passkey.
    let key = id_hash.clone();
    let saved = state
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let updated = tx.execute(
                "UPDATE login_sessions SET passkey_count = ?1
                 WHERE id_hash = ?2 AND passkey_id = ?3",
                params![i64::from(count), key, passkey.id],
            )? > 0;
            let found = updated
                || tx
                    .query_row(
                        "SELECT 1 FROM login_sessions WHERE id_hash = ?1",
                        [&key],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
            tx.commit()?;
            Ok((updated, found))
        })
        .await;
    match saved {
        Ok((true, _)) => {}
        Ok((false, true)) => return ApiError::passkey_unlock_failed().into_response(),
        Ok((false, false)) => return state.sign_in_gone(&id_hash),
        Err(e) => return state.internal("save a sign count", e).into_response(),
    }
    match state.finish_unlock(&id_hash).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(resp) => resp,
    }
}
