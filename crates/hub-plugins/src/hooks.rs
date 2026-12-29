use std::path::PathBuf;
use std::time::Duration;

use crate::service::{KEEP, LIMIT, PluginDrivers, SETTLE_LIMIT, SYNC};

#[cfg(test)]
mod tests;

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// `None` is [`LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub job_limit: Option<Duration>,
    /// `None` is [`SETTLE_LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub settle_limit: Option<Duration>,
    /// `None` is [`SYNC`].
    #[cfg(feature = "test-hooks")]
    pub sync: Option<Duration>,
    /// `None` is [`KEEP`].
    #[cfg(feature = "test-hooks")]
    pub job_keep: Option<Duration>,
    /// `None` is on, as it always is outside tests.
    #[cfg(feature = "test-hooks")]
    pub auto_updates: Option<bool>,
    /// Manages the plugins of every kind of agent instead of the kind's own driver.
    #[cfg(feature = "test-hooks")]
    pub drivers: Option<PluginDrivers>,
    /// The git to run instead of the one on PATH; an empty path is as if there were none. Not
    /// checked for `.cmd` or `.bat`.
    #[cfg(feature = "test-hooks")]
    pub git: Option<PathBuf>,
}

impl Hooks {
    /// How long a job may take.
    pub fn job_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.job_limit {
            return limit;
        }
        LIMIT
    }

    /// How long an update may take in each agent.
    pub fn settle_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.settle_limit {
            return limit;
        }
        SETTLE_LIMIT
    }

    /// How often the agents are looked at for plugins that are not as they are set.
    pub fn sync(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.sync {
            return every;
        }
        SYNC
    }

    /// How long a failed job is kept.
    pub fn job_keep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(keep) = self.job_keep {
            return keep;
        }
        KEEP
    }

    /// Whether anything is checked or updated without being asked.
    pub fn auto_updates(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        if let Some(on) = self.auto_updates {
            return on;
        }
        true
    }

    /// What manages the agents' plugins instead of each kind's own driver, when a test set it.
    pub fn drivers(&self) -> Option<PluginDrivers> {
        #[cfg(feature = "test-hooks")]
        return self.drivers.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// The git to run: the one a test set, else the one on the process's PATH, unless it is a
    /// `.cmd` or `.bat`.
    pub fn git(&self) -> Option<PathBuf> {
        #[cfg(feature = "test-hooks")]
        let given = self.git.as_deref();
        #[cfg(not(feature = "test-hooks"))]
        let given = None;
        hub_folders::probe::git_to_run(given)
    }
}
