use std::time::Duration;

use crate::watch::WATCH_SWEEP_EVERY;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub watch_sweep: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub upload_throttle: Option<u64>,
    #[cfg(feature = "test-hooks")]
    pub job_item_delay: Option<Duration>,
}

impl Hooks {
    pub fn watch_sweep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.watch_sweep {
            return every;
        }
        WATCH_SWEEP_EVERY
    }

    pub fn upload_throttle(&self) -> Option<u64> {
        #[cfg(feature = "test-hooks")]
        return self.upload_throttle;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    pub fn job_item_delay(&self) -> Option<Duration> {
        #[cfg(feature = "test-hooks")]
        return self.job_item_delay;
        #[cfg(not(feature = "test-hooks"))]
        None
    }
}
