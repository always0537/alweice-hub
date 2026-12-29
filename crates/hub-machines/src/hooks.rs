use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_ssh::Ssh;
use tokio::sync::{Notify, Semaphore};

use crate::events::{RELAY_GRACE, RELAY_PONG_TIMEOUT};
use crate::machines::START_WAIT;
use crate::machines::add::INSTALL_BASE;
use crate::messages::MAIL_WAIT;
use crate::messages::requests::REQUEST_WAIT;

/// Switches for tests; without the `test-hooks` feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    /// Every ssh run reads this config file instead of the user's `~/.ssh/config`.
    #[cfg(feature = "test-hooks")]
    pub ssh_config: Option<PathBuf>,
    /// The `ssh` and `ssh-keygen` the machines run instead of the ones found on this machine
    /// (a test's `ssh` that stops answering, as a machine gone quiet does).
    #[cfg(feature = "test-hooks")]
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    /// `None` is [`START_WAIT`].
    #[cfg(feature = "test-hooks")]
    pub remote_start_wait: Option<Duration>,
    /// Instead of [`INSTALL_BASE`] (`<base>/install.sh`, `<base>/install.ps1`).
    #[cfg(feature = "test-hooks")]
    pub install_base: Option<String>,
    /// The `hubId` the `hub` step of adding a machine reads instead of the remote's (a hub
    /// installed by the test itself has an id the test cannot know beforehand).
    #[cfg(feature = "test-hooks")]
    pub add_hub_id: Option<String>,
    /// The `hub` step of adding a machine waits for a permit of this once it has read the
    /// `hubId`, so a test can cancel it there.
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<Semaphore>>,
    /// `None` is [`RELAY_GRACE`].
    #[cfg(feature = "test-hooks")]
    pub relay_grace: Option<Duration>,
    /// `None` is [`RELAY_PONG_TIMEOUT`].
    #[cfg(feature = "test-hooks")]
    pub relay_pong_timeout: Option<Duration>,
    /// `None` is [`MAIL_WAIT`].
    #[cfg(feature = "test-hooks")]
    pub mail_wait: Option<Duration>,
    /// `None` is [`REQUEST_WAIT`].
    #[cfg(feature = "test-hooks")]
    pub request_wait: Option<Duration>,
    /// The update batch a core carries on after its restart waits for a permit of this once the
    /// result of its own update has been taken over, so a test can connect the machines first.
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<Notify>>,
}

impl Hooks {
    /// The SSH calls for the machines, with the test's ssh config when there is one.
    pub fn ssh(&self, data_dir: PathBuf, askpass_exe: PathBuf) -> Ssh {
        #[allow(unused_mut)]
        let mut ssh = Ssh::new(data_dir, askpass_exe);
        #[cfg(feature = "test-hooks")]
        if let Some((program, keygen)) = &self.ssh_programs {
            ssh = ssh.with_ssh_program(program.clone(), keygen.clone());
        }
        #[cfg(feature = "test-hooks")]
        if let Some(config) = &self.ssh_config {
            ssh = ssh.with_config_file(config.clone());
        }
        ssh
    }

    /// How long a remote core may take to answer through a new forward.
    pub fn remote_start_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.remote_start_wait {
            return wait;
        }
        START_WAIT
    }

    /// Where a machine being added downloads the install script from.
    pub fn install_base(&self) -> &str {
        #[cfg(feature = "test-hooks")]
        if let Some(base) = &self.install_base {
            return base;
        }
        INSTALL_BASE
    }

    /// The `hubId` adding a machine reads instead of the remote's, when a test set one.
    pub fn add_hub_id(&self) -> Option<&str> {
        #[cfg(feature = "test-hooks")]
        return self.add_hub_id.as_deref();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// What the `hub` step of adding a machine waits for, when a test set it.
    pub fn add_hold(&self) -> Option<Arc<Semaphore>> {
        #[cfg(feature = "test-hooks")]
        return self.add_hold.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How long the browser the last relay held is kept after its socket ends.
    pub fn relay_grace(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(grace) = self.relay_grace {
            return grace;
        }
        RELAY_GRACE
    }

    /// How long a relay may answer no ping before its socket is closed.
    pub fn relay_pong_timeout(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(timeout) = self.relay_pong_timeout {
            return timeout;
        }
        RELAY_PONG_TIMEOUT
    }

    /// How long the Hub a message is for may take.
    pub fn mail_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.mail_wait {
            return wait;
        }
        MAIL_WAIT
    }

    /// How long an agent waits for the Hub that owns its session to do what it called a tool for.
    pub fn request_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.request_wait {
            return wait;
        }
        REQUEST_WAIT
    }

    /// What carrying on an update batch after a restart waits for, when a test set it.
    pub fn carry_on_hold(&self) -> Option<Arc<Notify>> {
        #[cfg(feature = "test-hooks")]
        return self.carry_on_hold.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }
}
