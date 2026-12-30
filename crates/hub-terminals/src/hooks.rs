use std::time::Duration;

const BUSY_EVERY: Duration = Duration::from_secs(1);
const FIRST_SIZE_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub busy_every: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub first_size_wait: Option<Duration>,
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
}
