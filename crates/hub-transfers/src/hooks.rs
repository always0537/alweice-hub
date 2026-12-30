use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub transfer_item_delay: Option<Duration>,
}

impl Hooks {
    pub fn transfer_item_delay(&self) -> Option<Duration> {
        #[cfg(feature = "test-hooks")]
        return self.transfer_item_delay;
        #[cfg(not(feature = "test-hooks"))]
        None
    }
}
