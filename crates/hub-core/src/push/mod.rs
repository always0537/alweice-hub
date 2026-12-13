//! Web Push (PRD-25): the push core. The browsers' subscriptions (one per sign-in), the Hub's
//! VAPID key, and sending a message: encrypted for one browser (RFC 8291), signed with the VAPID
//! key (RFC 8292) and POSTed to the browser's push service through `hub-http`.
// Used by the push API and the notifier (PRD25-S2).
#![cfg_attr(not(test), allow(dead_code))]

mod crypto;
#[cfg(any(test, feature = "test-hooks"))]
pub mod testing;
mod vapid;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::OptionalExtension;

use crate::clock::Clock;
use crate::log::Log;
use crate::server::Db;
use vapid::Vapid;

#[cfg(test)]
mod tests;

// Not used before the next commits (store and send). TODO(this PR): drop.
#[cfg_attr(test, allow(dead_code))]
/// A subscription as the browser gave it (`PushSubscription.toJSON()`), keys decoded.
pub struct NewSubscription {
    pub endpoint: String,
    pub p256dh: Vec<u8>,
    pub auth: Vec<u8>,
}

#[cfg_attr(test, allow(dead_code))]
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

#[cfg_attr(test, allow(dead_code))]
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
}
