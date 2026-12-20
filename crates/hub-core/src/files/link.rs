//! `POST /api/files/link` and `POST /api/files/link/resolve` (PRD-37 I12): a file tab's address
//! holds its machine and path encrypted, so the path does not show in the address bar, the
//! browser's history or a link that is passed on. Only this core reads them: the key is in its
//! data folder, and the routes are never forwarded.

use std::path::Path;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use serde_json::{Value, json};

use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

pub(crate) const LINK_PATH: &str = "/api/files/link";
pub(crate) const RESOLVE_PATH: &str = "/api/files/link/resolve";

/// In the data folder. Removing it makes every link made before it gone.
const KEY_FILE: &str = "url-key";
const KEY_LEN: usize = 32;

/// The key, read or made the first time a link is made or read; the lock keeps two first
/// requests at once from making two.
#[derive(Default)]
pub(crate) struct LinkKey(tokio::sync::Mutex<Option<[u8; KEY_LEN]>>);

impl LinkKey {
    async fn get(&self, data_dir: &Path) -> std::io::Result<[u8; KEY_LEN]> {
        let mut cached = self.0.lock().await;
        if let Some(key) = *cached {
            return Ok(key);
        }
        let path = data_dir.join(KEY_FILE);
        let stored = tokio::fs::read(&path)
            .await
            .ok()
            .and_then(|bytes| <[u8; KEY_LEN]>::try_from(bytes.as_slice()).ok());
        let key = match stored {
            Some(key) => key,
            None => {
                let key = rand::random::<[u8; KEY_LEN]>();
                tokio::task::spawn_blocking(move || {
                    hub_platform::native().write_private_file(&path, &key)
                })
                .await
                .map_err(std::io::Error::other)??;
                key
            }
        };
        *cached = Some(key);
        Ok(key)
    }
}

fn sealing_key(key: &[u8; KEY_LEN]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("a 32-byte key"))
}

/// `base64url(nonce ‖ ciphertext ‖ tag)` of `{"m": machine, "p": path}`, with a new random
/// nonce each time.
pub(crate) fn seal(key: &[u8; KEY_LEN], machine: &str, path: &str) -> String {
    let nonce = rand::random::<[u8; NONCE_LEN]>();
    let mut sealed = json!({ "m": machine, "p": path }).to_string().into_bytes();
    sealing_key(key)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut sealed,
        )
        .expect("a message this small seals");
    let mut code = nonce.to_vec();
    code.extend(sealed);
    URL_SAFE_NO_PAD.encode(code)
}

/// The machine and path `code` holds; `None` when it is not one of this key's codes (another
/// key's, changed, cut short, or not base64url).
pub(crate) fn open(key: &[u8; KEY_LEN], code: &str) -> Option<(String, String)> {
    let bytes = URL_SAFE_NO_PAD.decode(code).ok()?;
    if bytes.len() < NONCE_LEN {
        return None;
    }
    let (nonce, sealed) = bytes.split_at(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let mut sealed = sealed.to_vec();
    let plain = sealing_key(key)
        .open_in_place(nonce, Aad::empty(), &mut sealed)
        .ok()?;
    let value: Value = serde_json::from_slice(plain).ok()?;
    Some((
        value.get("m")?.as_str()?.to_string(),
        value.get("p")?.as_str()?.to_string(),
    ))
}

fn link_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "LINK_GONE",
        "This link no longer works.",
    )
}

async fn key_of(state: &AppState) -> Result<[u8; KEY_LEN], ApiError> {
    state
        .files
        .link_key
        .get(&state.config.data_dir)
        .await
        .map_err(|e| state.internal("read the file link key", e))
}

/// `POST /api/files/link` with `{"machine", "path"}`: `{"code"}`. Neither is checked: a link
/// may name a machine or file that is gone by the time it is opened.
pub(crate) async fn create(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let fields = object(body).and_then(|body| {
        let machine = string_field(&body, "machine")?.to_string();
        let path = string_field(&body, "path")?.to_string();
        Ok((machine, path))
    });
    let (machine, path) = match fields {
        Ok(fields) => fields,
        Err(e) => return e.into_response(),
    };
    match key_of(&state).await {
        Ok(key) => Json(json!({ "code": seal(&key, &machine, &path) })).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/files/link/resolve` with `{"code"}`: `{"machine", "path"}`, or 404 `LINK_GONE`.
pub(crate) async fn resolve(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let code = match object(body).and_then(|body| Ok(string_field(&body, "code")?.to_string())) {
        Ok(code) => code,
        Err(e) => return e.into_response(),
    };
    let key = match key_of(&state).await {
        Ok(key) => key,
        Err(e) => return e.into_response(),
    };
    match open(&key, &code) {
        Some((machine, path)) => Json(json!({ "machine": machine, "path": path })).into_response(),
        None => link_gone().into_response(),
    }
}
