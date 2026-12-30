use std::time::Duration;

const BUSY_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub busy_every: Option<Duration>,
}

impl Hooks {
    pub(crate) fn busy_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.busy_every {
            return every;
        }
        BUSY_EVERY
    }
}
