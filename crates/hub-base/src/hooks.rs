use std::time::Duration;

use crate::lock::LOCK_AFTER_SECS;

pub const PING_EVERY: Duration = Duration::from_secs(20);

pub const UPLOAD_IDLE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct BaseHooks {
    #[cfg(feature = "test-hooks")]
    pub lock_idle_secs: Option<i64>,
    #[cfg(feature = "test-hooks")]
    pub upload_idle: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub events_capacity: Option<usize>,
    #[cfg(feature = "test-hooks")]
    pub events_ping: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub hang: bool,
    #[cfg(feature = "test-hooks")]
    pub version: Option<String>,
}

impl BaseHooks {
    pub fn lock_after_secs(&self) -> i64 {
        #[cfg(feature = "test-hooks")]
        if let Some(secs) = self.lock_idle_secs {
            return secs;
        }
        LOCK_AFTER_SECS
    }

    pub fn upload_idle(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(idle) = self.upload_idle {
            return idle;
        }
        UPLOAD_IDLE
    }

    pub fn events_capacity(&self) -> Option<usize> {
        #[cfg(feature = "test-hooks")]
        return self.events_capacity;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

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

    pub fn version(&self) -> &str {
        #[cfg(feature = "test-hooks")]
        if let Some(v) = &self.version {
            return v;
        }
        env!("CARGO_PKG_VERSION")
    }
}
