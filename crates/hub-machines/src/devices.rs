use std::cmp::Reverse;
use std::collections::HashSet;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use hub_base::auth::{Auth, cleared_cookie};
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::MachinesState;
use crate::errors;

pub const DEVICES_PATH: &str = "/api/devices";
pub const DEVICE_PATH: &str = "/api/devices/{id}";

pub(crate) const UNKNOWN_DEVICE: &str = "Unknown device";

const NAME_MAX_CHARS: usize = 60;

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(DEVICES_PATH, get(list))
        .route(DEVICE_PATH, patch(rename).delete(remove))
}

struct Device {
    id_hash: String,
    id: Option<String>,
    name: Option<String>,
    last_used_at: Option<i64>,
    passkey: bool,
}

const DEVICE_COLUMNS: &str = "id_hash, device_id, name, last_used_at, passkey_id IS NOT NULL";

fn device(r: &Row<'_>) -> rusqlite::Result<Device> {
    Ok(Device {
        id_hash: r.get(0)?,
        id: r.get(1)?,
        name: r.get(2)?,
        last_used_at: r.get(3)?,
        passkey: r.get(4)?,
    })
}

impl MachinesState {
    fn device_json(&self, device: &Device, this: &str, notifying: &HashSet<String>) -> Value {
        let now = self.clock.now();
        let locked = self
            .auth
            .locks
            .is_locked(&device.id_hash, now, self.auth.lock_after_secs());
        json!({
            "id": device.id,
            "name": device.name.as_deref().unwrap_or(UNKNOWN_DEVICE),
            "thisDevice": device.id_hash == this,
            "state": if locked { "locked" } else { "in_use" },
            "lastUsedAt": device.last_used_at,
            "passkey": device.passkey,
            "notifications": notifying.contains(&device.id_hash),
        })
    }
}

fn live_devices(c: &mut Connection, now: i64) -> rusqlite::Result<(Vec<Device>, Vec<String>)> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let expired = tx
        .prepare("SELECT id_hash FROM login_sessions WHERE expires_at <= ?1")?
        .query_map([now], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    tx.execute("DELETE FROM login_sessions WHERE expires_at <= ?1", [now])?;
    let devices = tx
        .prepare(&format!("SELECT {DEVICE_COLUMNS} FROM login_sessions"))?
        .query_map([], device)?
        .collect::<rusqlite::Result<Vec<Device>>>()?;
    tx.commit()?;
    Ok((devices, expired))
}

async fn list(State(state): State<MachinesState>, auth: Option<Extension<Auth>>) -> Response {
    let this = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let now = state.clock.now();
    let (mut devices, expired) = match state.db.call(move |c| live_devices(c, now)).await {
        Ok(found) => found,
        Err(e) => return state.internal("list devices", e).into_response(),
    };
    for id_hash in &expired {
        state.auth.locks.remove(id_hash);
    }
    let notifying = match state.push.with_subscription().await {
        Ok(notifying) => notifying,
        Err(e) => return state.internal("list devices", e).into_response(),
    };
    devices.sort_by_key(|d| (d.id_hash != this, Reverse(d.last_used_at)));
    let devices: Vec<Value> = devices
        .iter()
        .map(|d| state.device_json(d, &this, &notifying))
        .collect();
    Json(json!({ "devices": devices })).into_response()
}

fn new_name(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    let body = object(body)?;
    let name = string_field(&body, "name")?.trim();
    if (1..=NAME_MAX_CHARS).contains(&name.chars().count()) {
        Ok(name.to_string())
    } else {
        Err(ApiError::bad_request(
            "A device name must be 1 to 60 characters.",
        ))
    }
}

async fn rename(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let this = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let name = match new_name(body) {
        Ok(name) => name,
        Err(e) => return e.into_response(),
    };
    let now = state.clock.now();
    let renamed = state
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let changed = tx.execute(
                "UPDATE login_sessions SET name = ?1 WHERE device_id = ?2 AND expires_at > ?3",
                params![name, id, now],
            )?;
            let device = if changed == 0 {
                None
            } else {
                tx.query_row(
                    &format!("SELECT {DEVICE_COLUMNS} FROM login_sessions WHERE device_id = ?1"),
                    [&id],
                    device,
                )
                .optional()?
            };
            tx.commit()?;
            Ok(device)
        })
        .await;
    match renamed {
        Ok(Some(device)) => match state.push.with_subscription().await {
            Ok(notifying) => Json(state.device_json(&device, &this, &notifying)).into_response(),
            Err(e) => state.internal("rename a device", e).into_response(),
        },
        Ok(None) => errors::device_gone().into_response(),
        Err(e) => state.internal("rename a device", e).into_response(),
    }
}

async fn remove(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    let this = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let now = state.clock.now();
    let removed = state
        .db
        .call(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let id_hash: Option<String> = tx
                .query_row(
                    "SELECT id_hash FROM login_sessions WHERE device_id = ?1 AND expires_at > ?2",
                    params![id, now],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id_hash) = &id_hash {
                tx.execute("DELETE FROM login_sessions WHERE id_hash = ?1", [id_hash])?;
            }
            tx.commit()?;
            Ok(id_hash)
        })
        .await;
    let id_hash = match removed {
        Ok(Some(id_hash)) => id_hash,
        Ok(None) => return errors::device_gone().into_response(),
        Err(e) => return state.internal("remove a device", e).into_response(),
    };
    state.auth.locks.remove(&id_hash);
    let mut resp = StatusCode::NO_CONTENT.into_response();
    if id_hash == this {
        resp.headers_mut()
            .insert(header::SET_COOKIE, cleared_cookie(state.auth.port));
    }
    resp
}

#[cfg(test)]
mod tests;
