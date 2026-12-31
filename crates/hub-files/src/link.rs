//! The path is encrypted so it does not show in the address bar, the browser's history or a
//! link that is passed on.

use std::path::Path;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use serde_json::{Map, Value, json};

use crate::FilesState;

pub(crate) const LINK_PATH: &str = "/api/files/link";
pub(crate) const RESOLVE_PATH: &str = "/api/files/link/resolve";

const KEY_FILE: &str = "url-key";
const KEY_LEN: usize = 32;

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

pub(crate) struct Link {
    machine: String,
    path: String,
    diff: Option<Value>,
}

impl Link {
    fn asked(body: &Map<String, Value>) -> Result<Self, ApiError> {
        Ok(Self {
            machine: string_field(body, "machine")?.to_string(),
            path: string_field(body, "path")?.to_string(),
            diff: body.get("diff").map(asked_diff).transpose()?,
        })
    }

    fn json(&self, machine_key: &str, path_key: &str, diff_key: &str) -> Value {
        let mut fields = Map::new();
        fields.insert(machine_key.into(), json!(self.machine));
        fields.insert(path_key.into(), json!(self.path));
        if let Some(diff) = &self.diff {
            fields.insert(diff_key.into(), diff.clone());
        }
        Value::Object(fields)
    }
}

fn asked_diff(diff: &Value) -> Result<Value, ApiError> {
    let diff = diff
        .as_object()
        .ok_or_else(|| ApiError::bad_request("\"diff\" must be an object."))?;
    let root = string_field(diff, "root")?;
    let group = string_field(diff, "group")?;
    if !["uncommitted", "committed"].contains(&group) {
        return Err(ApiError::bad_request(
            "\"group\" must be \"uncommitted\" or \"committed\".",
        ));
    }
    let from = match diff.get("from") {
        None | Some(Value::Null) => None,
        Some(_) => Some(string_field(diff, "from")?),
    };
    Ok(json!({ "root": root, "group": group, "from": from }))
}

pub(crate) fn seal(key: &[u8; KEY_LEN], link: &Link) -> String {
    let nonce = rand::random::<[u8; NONCE_LEN]>();
    let mut sealed = link.json("m", "p", "d").to_string().into_bytes();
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

pub(crate) fn open(key: &[u8; KEY_LEN], code: &str) -> Option<Link> {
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
    Some(Link {
        machine: value.get("m")?.as_str()?.to_string(),
        path: value.get("p")?.as_str()?.to_string(),
        diff: value.get("d").cloned(),
    })
}

fn link_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "LINK_GONE",
        "This link no longer works.",
    )
}

async fn key_of(state: &FilesState) -> Result<[u8; KEY_LEN], ApiError> {
    state
        .files
        .link_key
        .get(&state.config.data_dir)
        .await
        .map_err(|e| state.internal("read the file link key", e))
}

pub(crate) async fn create(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let link = match object(body).and_then(|body| Link::asked(&body)) {
        Ok(link) => link,
        Err(e) => return e.into_response(),
    };
    match key_of(&state).await {
        Ok(key) => Json(json!({ "code": seal(&key, &link) })).into_response(),
        Err(e) => e.into_response(),
    }
}

pub(crate) async fn resolve(
    State(state): State<FilesState>,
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
        Some(link) => Json(link.json("machine", "path", "diff")).into_response(),
        None => link_gone().into_response(),
    }
}

#[cfg(test)]
mod tests;
