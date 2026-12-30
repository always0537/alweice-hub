use std::time::Duration;

use crate::service::{Service, offered};

const CALL_LIMIT: Duration = Duration::from_secs(60);

const LIST_LIMIT: Duration = Duration::from_secs(30);

const SIGN_IN_LIMIT: Duration = Duration::from_secs(30);

const CALLBACK_LIMIT: Duration = Duration::from_secs(35);

const REVOKE_LIMIT: Duration = Duration::from_secs(10);

const STOP_WAIT: Duration = Duration::from_secs(3);

const TICK: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub services: Option<Vec<Service>>,
    #[cfg(feature = "test-hooks")]
    pub call_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub list_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub sign_in_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub callback_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub revoke_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub stop_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub tick: Option<Duration>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) call: Duration,
    pub(crate) list: Duration,
    pub(crate) sign_in: Duration,
    pub(crate) callback: Duration,
    pub(crate) revoke: Duration,
    pub(crate) stop_wait: Duration,
    pub(crate) tick: Duration,
}

impl Hooks {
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
            call: CALL_LIMIT,
            list: LIST_LIMIT,
            sign_in: SIGN_IN_LIMIT,
            callback: CALLBACK_LIMIT,
            revoke: REVOKE_LIMIT,
            stop_wait: STOP_WAIT,
            tick: TICK,
        };
        #[cfg(feature = "test-hooks")]
        for (limit, hook) in [
            (&mut limits.call, self.call_limit),
            (&mut limits.list, self.list_limit),
            (&mut limits.sign_in, self.sign_in_limit),
            (&mut limits.callback, self.callback_limit),
            (&mut limits.revoke, self.revoke_limit),
            (&mut limits.stop_wait, self.stop_wait),
            (&mut limits.tick, self.tick),
        ] {
            *limit = hook.unwrap_or(*limit);
        }
        limits
    }
}
