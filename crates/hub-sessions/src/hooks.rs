use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_agent_base::session::SessionDriver;
#[cfg(feature = "test-hooks")]
use hub_agent_base::session::script::ScriptDriver;

use crate::quotas::{IDLE_EVERY, ReadOverride};
#[cfg(feature = "test-hooks")]
use crate::quotas::{ReadStarts, script::script_reader};
use crate::sessions::STOPPED_AFTER;
use crate::sign_ins::{KEEP, LIMIT};
use crate::variables::EVERY;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub session_script: Option<PathBuf>,
    #[cfg(feature = "test-hooks")]
    pub git: Option<PathBuf>,
    #[cfg(feature = "test-hooks")]
    pub folders_poll: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub quota_idle: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub variables_every: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub quota_script: Option<PathBuf>,
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<ReadStarts>,
    #[cfg(feature = "test-hooks")]
    pub sign_in_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub sign_in_keep: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub tool_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub picture_save_fail: bool,
    #[cfg(feature = "test-hooks")]
    pub stopped_after: Option<Duration>,
}

impl Hooks {
    pub fn session_driver(&self) -> Option<Arc<dyn SessionDriver>> {
        #[cfg(feature = "test-hooks")]
        if let Some(script) = &self.session_script {
            return Some(Arc::new(ScriptDriver::new(script.clone())));
        }
        None
    }

    pub fn git(&self) -> Option<PathBuf> {
        #[cfg(feature = "test-hooks")]
        let given = self.git.as_deref();
        #[cfg(not(feature = "test-hooks"))]
        let given = None;
        hub_folders::probe::git_to_run(given)
    }

    pub fn folders_poll(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.folders_poll {
            return every;
        }
        hub_folders::POLL_EVERY
    }

    pub fn quota_idle(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(idle) = self.quota_idle {
            return idle;
        }
        IDLE_EVERY
    }

    pub fn variables_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.variables_every {
            return every;
        }
        EVERY
    }

    pub fn quota_reader(&self) -> Option<ReadOverride> {
        #[cfg(feature = "test-hooks")]
        if let Some(script) = &self.quota_script {
            return Some(script_reader(script.clone()));
        }
        None
    }

    pub fn sign_in_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.sign_in_limit {
            return limit;
        }
        LIMIT
    }

    pub fn sign_in_keep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(keep) = self.sign_in_keep {
            return keep;
        }
        KEEP
    }

    pub fn tool_wait(&self) -> Option<Duration> {
        #[cfg(feature = "test-hooks")]
        return self.tool_wait;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    pub fn picture_save_fail(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        return self.picture_save_fail;
        #[cfg(not(feature = "test-hooks"))]
        false
    }

    pub fn stopped_after(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(after) = self.stopped_after {
            return after;
        }
        STOPPED_AFTER
    }
}
