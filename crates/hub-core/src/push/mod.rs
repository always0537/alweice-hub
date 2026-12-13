//! Web Push (PRD-25): the push core. The browsers' subscriptions (one per sign-in), the Hub's
//! VAPID key, and sending a message: encrypted for one browser (RFC 8291), signed with the VAPID
//! key (RFC 8292) and POSTed to the browser's push service through `hub-http`.
// Used by the push API and the notifier (PRD25-S2).
#![cfg_attr(not(test), allow(dead_code))]

mod crypto;
#[cfg(any(test, feature = "test-hooks"))]
pub mod testing;
mod vapid;

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use hub_http::ureq::http::Uri;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::clock::Clock;
use crate::devices::UNKNOWN_DEVICE;
use crate::log::Log;
use crate::server::Db;
use vapid::Vapid;

#[cfg(test)]
mod tests;

/// A subscription as the browser gave it (`PushSubscription.toJSON()`), keys decoded.
pub struct NewSubscription {
    pub endpoint: String,
    pub p256dh: Vec<u8>,
    pub auth: Vec<u8>,
}

/// A subscription to send to: checked when it was saved, its sign-in still valid, not gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub endpoint: String,
    pub p256dh: [u8; 65],
    pub auth: [u8; 16],
    pub id_hash: String,
    /// `login_sessions.name`, or "Unknown device" when it has none; for the log.
    pub device_name: String,
}

/// Why [`Push::save`] refused a subscription.
#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    /// Not a subscription: the endpoint is not an https URL of at most 2048 characters with a
    /// host, or the keys have the wrong length or form.
    Invalid,
    /// The endpoint is not on one of the four push services.
    UnknownService,
    /// The push service said this endpoint is gone (404 or 410); it is not taken back.
    Gone,
    Store(StoreError),
}

// Not used before the next commit (send). TODO(this PR): drop.
#[cfg_attr(test, allow(dead_code))]
/// Why [`Push::send`] did not deliver.
#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// The push service answered 404 or 410; the subscription is marked gone.
    Gone,
    /// Anything else: the status code (`"500"`) or what went wrong. Already logged.
    Failed(String),
}

/// A database error of the push core (not [`crate::store::StoreError`], which is about opening
/// the database): the error's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(pub String);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for StoreError {
    fn from(e: String) -> Self {
        StoreError(e)
    }
}

impl From<StoreError> for SaveError {
    fn from(e: StoreError) -> Self {
        SaveError::Store(e)
    }
}

/// The push services a subscription may point at (D2): an endpoint's host is one of these
/// domains or a subdomain of one.
const PUSH_SERVICES: &[&str] = &[
    // Google: Chrome, Chromium browsers other than Edge, Android.
    "fcm.googleapis.com",
    // Microsoft WNS: Edge.
    "notify.windows.com",
    // Apple: Safari, iPhone home screen apps.
    "push.apple.com",
    // Mozilla: Firefox.
    "push.services.mozilla.com",
];

/// The longest endpoint taken, in characters.
const MAX_ENDPOINT: usize = 2048;

/// Whether `endpoint` is a URL the core may POST to: https (also http when `allow_local`), at
/// most [`MAX_ENDPOINT`] characters, with a host (else [`SaveError::Invalid`]), and that host on
/// one of [`PUSH_SERVICES`] (else [`SaveError::UnknownService`]). `allow_local` (test builds)
/// also takes `127.0.0.1` and `localhost`, for the tests' push services; the core passes
/// `cfg!(feature = "test-hooks")`. The list keeps the Hub from POSTing into the local network
/// or anywhere a stored endpoint says.
fn check_endpoint(endpoint: &str, allow_local: bool) -> Result<(), SaveError> {
    if endpoint.chars().count() > MAX_ENDPOINT {
        return Err(SaveError::Invalid);
    }
    let uri: Uri = endpoint.parse().map_err(|_| SaveError::Invalid)?;
    match uri.scheme_str() {
        Some("https") => {}
        Some("http") if allow_local => {}
        _ => return Err(SaveError::Invalid),
    }
    let host = uri
        .host()
        .filter(|host| !host.is_empty())
        .ok_or(SaveError::Invalid)?
        .to_ascii_lowercase();
    let known = PUSH_SERVICES
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    let local = allow_local && (host == "127.0.0.1" || host == "localhost");
    if known || local {
        Ok(())
    } else {
        Err(SaveError::UnknownService)
    }
}

/// A stored row as a [`Subscription`]; `None` when its keys do not have the lengths `save`
/// checks (never stored that way).
fn subscription(
    endpoint: String,
    p256dh: Vec<u8>,
    auth: Vec<u8>,
    id_hash: String,
    name: Option<String>,
) -> Option<Subscription> {
    Some(Subscription {
        endpoint,
        p256dh: p256dh.try_into().ok()?,
        auth: auth.try_into().ok()?,
        id_hash,
        device_name: name.unwrap_or_else(|| UNKNOWN_DEVICE.to_string()),
    })
}

/// The subscriptions with `gone = 0` that `filter` (an SQL condition on `s`, the subscription,
/// and `l`, its sign-in) picks, with their device names.
fn query_subscriptions(
    conn: &Connection,
    filter: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<Subscription>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT s.endpoint, s.p256dh, s.auth, s.id_hash, l.name
         FROM push_subscriptions AS s
         LEFT JOIN login_sessions AS l ON l.id_hash = s.id_hash
         WHERE s.gone = 0 AND ({filter})
         ORDER BY s.endpoint"
    ))?;
    let rows = stmt.query_map(params, |r| {
        Ok(subscription(
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.extend(row?);
    }
    Ok(out)
}

#[cfg_attr(test, allow(dead_code))]
/// The timeouts of a push request.
#[derive(Debug, Clone, Copy)]
struct Timeouts {
    connect: Duration,
    total: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            connect: Duration::from_secs(5),
            total: Duration::from_secs(10),
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
/// The push core. Shared between tasks as `Arc<Push>`.
pub struct Push {
    db: Db,
    log: Log,
    clock: Arc<dyn Clock>,
    timeouts: Timeouts,
}

impl Push {
    pub(crate) fn new(db: Db, log: Log, clock: Arc<dyn Clock>) -> Push {
        Push {
            db,
            log,
            clock,
            timeouts: Timeouts::default(),
        }
    }

    #[allow(dead_code)]
    /// Short timeouts, for the test of a push service that never answers.
    #[cfg(test)]
    fn with_timeouts(mut self, connect: Duration, total: Duration) -> Push {
        self.timeouts = Timeouts { connect, total };
        self
    }

    /// The Hub's VAPID key, made and stored the first time it is needed. Two callers asking
    /// for the first time at once both get the one that was stored.
    async fn key(&self) -> Result<Vapid, StoreError> {
        let stored = self
            .db
            .call(|conn| {
                conn.query_row("SELECT pkcs8 FROM push_vapid WHERE id = 1", [], |r| {
                    r.get::<_, Vec<u8>>(0)
                })
                .optional()
            })
            .await?;
        let pkcs8 = match stored {
            Some(pkcs8) => pkcs8,
            None => {
                let made = Vapid::generate_pkcs8()?;
                self.db
                    .call(move |conn| {
                        conn.execute(
                            "INSERT INTO push_vapid (id, pkcs8) VALUES (1, ?1)
                             ON CONFLICT DO NOTHING",
                            [&made],
                        )?;
                        // Whichever key got there first.
                        conn.query_row("SELECT pkcs8 FROM push_vapid WHERE id = 1", [], |r| {
                            r.get(0)
                        })
                    })
                    .await?
            }
        };
        Ok(Vapid::from_pkcs8(&pkcs8)?)
    }

    /// The Hub's VAPID public key, base64url without padding (the browser's
    /// `applicationServerKey`). Makes the key the first time.
    pub async fn public_key(&self) -> Result<String, StoreError> {
        Ok(self.key().await?.public_key_b64())
    }

    /// Saves the subscription of sign-in `id_hash`: one per sign-in, so its other endpoint (if
    /// any) goes; an endpoint already saved for another sign-in moves to this one, with the new
    /// keys. An endpoint the push service said is gone stays out.
    pub async fn save(&self, id_hash: &str, sub: NewSubscription) -> Result<(), SaveError> {
        if sub.p256dh.len() != 65 || sub.p256dh[0] != 0x04 || sub.auth.len() != 16 {
            return Err(SaveError::Invalid);
        }
        check_endpoint(&sub.endpoint, cfg!(feature = "test-hooks"))?;
        let id_hash = id_hash.to_string();
        let saved = self
            .db
            .call(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let gone: Option<bool> = tx
                    .query_row(
                        "SELECT gone FROM push_subscriptions WHERE endpoint = ?1",
                        [&sub.endpoint],
                        |r| r.get(0),
                    )
                    .optional()?;
                if gone == Some(true) {
                    return Ok(false);
                }
                tx.execute(
                    "DELETE FROM push_subscriptions WHERE id_hash = ?1 AND endpoint <> ?2",
                    [&id_hash, &sub.endpoint],
                )?;
                tx.execute(
                    "INSERT INTO push_subscriptions (endpoint, p256dh, auth, id_hash)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (endpoint) DO UPDATE
                     SET p256dh = excluded.p256dh, auth = excluded.auth, id_hash = excluded.id_hash",
                    params![sub.endpoint, sub.p256dh, sub.auth, id_hash],
                )?;
                tx.commit()?;
                Ok(true)
            })
            .await
            .map_err(|e| SaveError::Store(StoreError(e)))?;
        if saved { Ok(()) } else { Err(SaveError::Gone) }
    }

    /// Deletes the subscription of sign-in `id_hash`; `Ok` also when it has none.
    pub async fn remove_for(&self, id_hash: &str) -> Result<(), StoreError> {
        let id_hash = id_hash.to_string();
        self.db
            .call(move |conn| {
                conn.execute(
                    "DELETE FROM push_subscriptions WHERE id_hash = ?1",
                    [&id_hash],
                )
            })
            .await?;
        Ok(())
    }

    /// The sign-ins (`id_hash`) that have a subscription that is not gone. Whether the sign-in
    /// is still valid is not checked: the device list only shows valid ones.
    pub async fn with_subscription(&self) -> Result<HashSet<String>, StoreError> {
        Ok(self
            .db
            .call(|conn| {
                let mut stmt =
                    conn.prepare("SELECT id_hash FROM push_subscriptions WHERE gone = 0")?;
                stmt.query_map([], |r| r.get(0))?.collect()
            })
            .await?)
    }

    /// The subscription of sign-in `id_hash`, if it has one that is not gone.
    pub async fn for_sign_in(&self, id_hash: &str) -> Result<Option<Subscription>, StoreError> {
        let id_hash = id_hash.to_string();
        let found = self
            .db
            .call(move |conn| query_subscriptions(conn, "s.id_hash = ?1", [&id_hash]))
            .await?;
        Ok(found.into_iter().next())
    }

    /// The subscriptions to send to: not gone, and their sign-in still valid. Deletes, in the
    /// same transaction, every subscription (gone or not) whose sign-in has ended or is no
    /// longer there (ADR-25-2: no hook where sign-ins are deleted, no foreign keys).
    pub async fn live(&self) -> Result<Vec<Subscription>, StoreError> {
        let now = self.clock.now();
        Ok(self
            .db
            .call(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute(
                    "DELETE FROM push_subscriptions
                     WHERE NOT EXISTS (
                         SELECT 1 FROM login_sessions AS l
                         WHERE l.id_hash = push_subscriptions.id_hash AND l.expires_at > ?1
                     )",
                    [now],
                )?;
                // Every row left has a valid sign-in.
                let live = query_subscriptions(&tx, "l.id_hash IS NOT NULL", [])?;
                tx.commit()?;
                Ok(live)
            })
            .await?)
    }
}
