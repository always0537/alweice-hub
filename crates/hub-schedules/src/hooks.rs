use jiff::tz::TimeZone;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub zone: Option<TimeZone>,
}

impl Hooks {
    pub fn zone(&self) -> TimeZone {
        #[cfg(feature = "test-hooks")]
        if let Some(zone) = &self.zone {
            return zone.clone();
        }
        TimeZone::system()
    }
}
