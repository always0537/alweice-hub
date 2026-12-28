use std::time::Duration;

use crate::watch::WATCH_SWEEP_EVERY;

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// `None` is [`WATCH_SWEEP_EVERY`].
    #[cfg(feature = "test-hooks")]
    pub watch_sweep: Option<Duration>,
    /// `None` is as fast as it comes.
    #[cfg(feature = "test-hooks")]
    pub upload_throttle: Option<u64>,
    /// `None` waits not at all.
    #[cfg(feature = "test-hooks")]
    pub job_item_delay: Option<Duration>,
}

impl Hooks {
    /// How often expired file watch leases are swept.
    pub fn watch_sweep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.watch_sweep {
            return every;
        }
        WATCH_SWEEP_EVERY
    }

    /// How many bytes a second an upload is written at most; `None` is no limit.
    pub fn upload_throttle(&self) -> Option<u64> {
        #[cfg(feature = "test-hooks")]
        return self.upload_throttle;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How long a copy or move job waits before each item that is not a folder.
    pub fn job_item_delay(&self) -> Option<Duration> {
        #[cfg(feature = "test-hooks")]
        return self.job_item_delay;
        #[cfg(not(feature = "test-hooks"))]
        None
    }
}
