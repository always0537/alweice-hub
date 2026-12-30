use std::time::Duration;

const BUSY_EVERY: Duration = Duration::from_secs(1);
const FIRST_SIZE_WAIT: Duration = Duration::from_secs(2);
const BEAT_EVERY: Duration = Duration::from_secs(2);
const STALE_AFTER: Duration = Duration::from_secs(6);
const TYPED_TOLD_EVERY: Duration = Duration::from_secs(10);
const TYPED_KEPT_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub busy_every: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub first_size_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub beat_every: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub stale_after: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub typed_told_every: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub typed_kept_every: Option<Duration>,
}

impl Hooks {
    pub(crate) fn busy_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.busy_every {
            return every;
        }
        BUSY_EVERY
    }

    pub(crate) fn first_size_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.first_size_wait {
            return wait;
        }
        FIRST_SIZE_WAIT
    }

    pub(crate) fn beat_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.beat_every {
            return every;
        }
        BEAT_EVERY
    }

    pub(crate) fn stale_after(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(after) = self.stale_after {
            return after;
        }
        STALE_AFTER
    }

    pub(crate) fn typed_told_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.typed_told_every {
            return every;
        }
        TYPED_TOLD_EVERY
    }

    pub(crate) fn typed_kept_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.typed_kept_every {
            return every;
        }
        TYPED_KEPT_EVERY
    }
}
