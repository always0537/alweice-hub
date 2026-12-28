//! The switches for tests of what is in this crate.

use std::time::Duration;

use crate::lock::LOCK_AFTER_SECS;

/// How often an event socket is pinged and a browser's sign-in checked again.
pub const PING_EVERY: Duration = Duration::from_secs(20);

/// How long an upload may go without a byte before it counts as stopped (D3).
pub const UPLOAD_IDLE: Duration = Duration::from_secs(60);

/// Without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct BaseHooks {
    /// How many seconds a browser may go unused before it locks; `None` is [`LOCK_AFTER_SECS`].
    #[cfg(feature = "test-hooks")]
    pub lock_idle_secs: Option<i64>,
    /// `None` is [`UPLOAD_IDLE`].
    #[cfg(feature = "test-hooks")]
    pub upload_idle: Option<Duration>,
    /// How far an event socket may fall behind before it is closed; `None` is the bus's default.
    #[cfg(feature = "test-hooks")]
    pub events_capacity: Option<usize>,
    /// `None` is [`PING_EVERY`].
    #[cfg(feature = "test-hooks")]
    pub events_ping: Option<Duration>,
    /// Every `/api/*` request is accepted and never answered, like a core that is stuck.
    #[cfg(feature = "test-hooks")]
    pub hang: bool,
    /// The version reported instead of the package version.
    #[cfg(feature = "test-hooks")]
    pub version: Option<String>,
}

impl BaseHooks {
    /// How many seconds a browser may go unused before it locks.
    pub fn lock_after_secs(&self) -> i64 {
        #[cfg(feature = "test-hooks")]
        if let Some(secs) = self.lock_idle_secs {
            return secs;
        }
        LOCK_AFTER_SECS
    }

    /// How long an upload may go without a byte before it counts as stopped.
    pub fn upload_idle(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(idle) = self.upload_idle {
            return idle;
        }
        UPLOAD_IDLE
    }

    /// The broadcast capacity of the event bus, when a test set one.
    pub fn events_capacity(&self) -> Option<usize> {
        #[cfg(feature = "test-hooks")]
        return self.events_capacity;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How often an event socket is pinged and its sign-in checked again.
    pub fn events_ping(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.events_ping {
            return every;
        }
        PING_EVERY
    }

    pub fn hang(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        return self.hang;
        #[cfg(not(feature = "test-hooks"))]
        false
    }

    /// The version this core reports.
    pub fn version(&self) -> &str {
        #[cfg(feature = "test-hooks")]
        if let Some(v) = &self.version {
            return v;
        }
        env!("CARGO_PKG_VERSION")
    }
}
