//! The lock on browser sign-ins (PRD-27). Each sign-in is a device: a row of `login_sessions`
//! with a random `device_id` and a name taken from its browser's User-Agent.

pub(crate) mod device;

use axum::http::{HeaderMap, header};
use rusqlite::{Connection, params};

use self::device::device_name;

#[cfg(test)]
mod tests;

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
