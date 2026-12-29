use std::time::Duration;

use crate::service::{Service, offered};

/// How long signing in may take, the user's own part left out: each of finding the sign-in page and
/// getting tokens.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(30);

/// How long the browser waits for the end of a sign-in, which goes on after that: longer than
/// getting tokens, and shorter than the web app waits.
const CALLBACK_LIMIT: Duration = Duration::from_secs(35);

const REVOKE_LIMIT: Duration = Duration::from_secs(10);

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// `None` is what the Hub offers.
    #[cfg(feature = "test-hooks")]
    pub services: Option<Vec<Service>>,
    /// `None` is [`SIGN_IN_LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub sign_in_limit: Option<Duration>,
    /// `None` is [`CALLBACK_LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub callback_limit: Option<Duration>,
    /// `None` is [`REVOKE_LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub revoke_limit: Option<Duration>,
}

/// How long things may take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) sign_in: Duration,
    pub(crate) callback: Duration,
    pub(crate) revoke: Duration,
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
            callback: CALLBACK_LIMIT,
            revoke: REVOKE_LIMIT,
        };
        #[cfg(feature = "test-hooks")]
        for (limit, hook) in [
            (&mut limits.sign_in, self.sign_in_limit),
            (&mut limits.callback, self.callback_limit),
            (&mut limits.revoke, self.revoke_limit),
        ] {
            *limit = hook.unwrap_or(*limit);
        }
        limits
    }
}
