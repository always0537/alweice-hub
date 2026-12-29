use std::time::Duration;

use crate::service::{Service, offered};

/// How long signing in may take, the user's own part left out: each of finding the sign-in page and
/// getting tokens.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(30);

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// `None` is what the Hub offers.
    #[cfg(feature = "test-hooks")]
    pub services: Option<Vec<Service>>,
    /// `None` is [`SIGN_IN_LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub sign_in_limit: Option<Duration>,
}

/// How long things may take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) sign_in: Duration,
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

    pub(crate) fn limits(&self) -> Limits {
        #[cfg_attr(not(feature = "test-hooks"), allow(unused_mut))]
        let mut limits = Limits {
            sign_in: SIGN_IN_LIMIT,
        };
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.sign_in_limit {
            limits.sign_in = limit;
        }
        limits
    }
}
