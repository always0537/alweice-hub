use std::time::Duration;

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// `None` waits not at all.
    #[cfg(feature = "test-hooks")]
    pub transfer_item_delay: Option<Duration>,
}

impl Hooks {
    /// How long a transfer waits before each file or link.
    pub fn transfer_item_delay(&self) -> Option<Duration> {
        #[cfg(feature = "test-hooks")]
        return self.transfer_item_delay;
        #[cfg(not(feature = "test-hooks"))]
        None
    }
}
