use std::time::Duration;

use jiff::tz::TimeZone;

const LOOK_EVERY: Duration = Duration::from_secs(30);
const SCRIPT_WAIT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub zone: Option<TimeZone>,
    #[cfg(feature = "test-hooks")]
    pub script_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub look_every: Option<Duration>,
}

impl Hooks {
    pub fn zone(&self) -> TimeZone {
        #[cfg(feature = "test-hooks")]
        if let Some(zone) = &self.zone {
            return zone.clone();
        }
        TimeZone::system()
    }

    pub fn script_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.script_wait {
            return wait;
        }
        SCRIPT_WAIT
    }

    pub fn look_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.look_every {
            return every;
        }
        LOOK_EVERY
    }
}
