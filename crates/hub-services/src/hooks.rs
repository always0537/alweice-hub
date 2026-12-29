use crate::service::{Service, offered};

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// `None` is what the Hub offers.
    #[cfg(feature = "test-hooks")]
    pub services: Option<Vec<Service>>,
}

impl Hooks {
    /// The services there are.
    pub(crate) fn services(&self) -> Vec<Service> {
        #[cfg(feature = "test-hooks")]
        if let Some(services) = &self.services {
            return services.clone();
        }
        offered()
    }
}
