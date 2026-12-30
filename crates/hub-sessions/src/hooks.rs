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

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// Every agent's sessions are read through a [`ScriptDriver`] on this file, which it reads
    /// again on every driver call.
    #[cfg(feature = "test-hooks")]
    pub session_script: Option<PathBuf>,
    /// The git to run instead of the one on PATH; an empty path is as if there were none. Not
    /// checked for `.cmd` or `.bat`.
    #[cfg(feature = "test-hooks")]
    pub git: Option<PathBuf>,
    /// `None` is [`hub_folders::POLL_EVERY`].
    #[cfg(feature = "test-hooks")]
    pub folders_poll: Option<Duration>,
    /// `None` is [`IDLE_EVERY`].
    #[cfg(feature = "test-hooks")]
    pub quota_idle: Option<Duration>,
    /// `None` is [`EVERY`].
    #[cfg(feature = "test-hooks")]
    pub variables_every: Option<Duration>,
    /// Every agent's quota is read from this file instead of from its agent, read again on every
    /// read.
    #[cfg(feature = "test-hooks")]
    pub quota_script: Option<PathBuf>,
    /// Where the quota service notes the start of every read; `None` notes nothing.
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<ReadStarts>,
    /// `None` is [`LIMIT`].
    #[cfg(feature = "test-hooks")]
    pub sign_in_limit: Option<Duration>,
    /// `None` is [`KEEP`].
    #[cfg(feature = "test-hooks")]
    pub sign_in_keep: Option<Duration>,
    /// How long every agent waits for a call of a tool; `None` is what its kind says.
    #[cfg(feature = "test-hooks")]
    pub tool_wait: Option<Duration>,
    /// `render_html` fails every time it saves a copy.
    #[cfg(feature = "test-hooks")]
    pub picture_save_fail: bool,
    #[cfg(feature = "test-hooks")]
    pub stopped_after: Option<Duration>,
}

impl Hooks {
    /// The driver that replaces every adapter's session driver, when a test set one.
    pub fn session_driver(&self) -> Option<Arc<dyn SessionDriver>> {
        #[cfg(feature = "test-hooks")]
        if let Some(script) = &self.session_script {
            return Some(Arc::new(ScriptDriver::new(script.clone())));
        }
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

    /// How often the working folders are looked at.
    pub fn folders_poll(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.folders_poll {
            return every;
        }
        hub_folders::POLL_EVERY
    }

    /// How long an agent idles before its quota is read again.
    pub fn quota_idle(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(idle) = self.quota_idle {
            return idle;
        }
        IDLE_EVERY
    }

    /// How often the agents' settings files are brought in step with their variables.
    pub fn variables_every(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.variables_every {
            return every;
        }
        EVERY
    }

    /// What every quota read goes through instead of the agent's reader, when a test set it.
    pub fn quota_reader(&self) -> Option<ReadOverride> {
        #[cfg(feature = "test-hooks")]
        if let Some(script) = &self.quota_script {
            return Some(script_reader(script.clone()));
        }
        None
    }

    /// How long a sign-in to an agent's account may take.
    pub fn sign_in_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.sign_in_limit {
            return limit;
        }
        LIMIT
    }

    /// How long the result of a sign-in to an agent's account is kept.
    pub fn sign_in_keep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(keep) = self.sign_in_keep {
            return keep;
        }
        KEEP
    }

    /// How long every agent waits for a call of a tool, when a test set it.
    pub fn tool_wait(&self) -> Option<Duration> {
        #[cfg(feature = "test-hooks")]
        return self.tool_wait;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// Whether `render_html` fails every time it saves a copy.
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
