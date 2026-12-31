#[cfg(feature = "test-hooks")]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::git::{Git, GitProgram};
use crate::service::{KEEP, LIMIT, PluginDrivers, SETTLE_LIMIT, SYNC};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub job_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub settle_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub sync: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub job_keep: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub auto_updates: Option<bool>,
    #[cfg(feature = "test-hooks")]
    pub drivers: Option<PluginDrivers>,
    #[cfg(feature = "test-hooks")]
    pub git: Option<PathBuf>,
}

impl Hooks {
    pub fn job_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.job_limit {
            return limit;
        }
        LIMIT
    }

    pub fn settle_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.settle_limit {
            return limit;
        }
        SETTLE_LIMIT
    }

    pub fn sync(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.sync {
            return every;
        }
        SYNC
    }

    pub fn job_keep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(keep) = self.job_keep {
            return keep;
        }
        KEEP
    }

    pub fn auto_updates(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        if let Some(on) = self.auto_updates {
            return on;
        }
        true
    }

    pub fn drivers(&self) -> Option<PluginDrivers> {
        #[cfg(feature = "test-hooks")]
        return self.drivers.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    pub fn git(&self) -> Option<Arc<dyn Git>> {
        #[cfg(feature = "test-hooks")]
        let given = self.git.as_deref();
        #[cfg(not(feature = "test-hooks"))]
        let given = None;
        let program = hub_folders::probe::git_to_run(given)?;
        Some(Arc::new(GitProgram(program)))
    }
}
