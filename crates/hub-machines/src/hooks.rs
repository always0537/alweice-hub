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

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub ssh_config: Option<PathBuf>,
    #[cfg(feature = "test-hooks")]
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    #[cfg(feature = "test-hooks")]
    pub remote_start_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub install_base: Option<String>,
    #[cfg(feature = "test-hooks")]
    pub add_hub_id: Option<String>,
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<Semaphore>>,
    #[cfg(feature = "test-hooks")]
    pub relay_grace: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub relay_pong_timeout: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub mail_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub request_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<Notify>>,
}

impl Hooks {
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

    pub fn remote_start_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.remote_start_wait {
            return wait;
        }
        START_WAIT
    }

    pub fn install_base(&self) -> &str {
        #[cfg(feature = "test-hooks")]
        if let Some(base) = &self.install_base {
            return base;
        }
        INSTALL_BASE
    }

    pub fn add_hub_id(&self) -> Option<&str> {
        #[cfg(feature = "test-hooks")]
        return self.add_hub_id.as_deref();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    pub fn add_hold(&self) -> Option<Arc<Semaphore>> {
        #[cfg(feature = "test-hooks")]
        return self.add_hold.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    pub fn relay_grace(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(grace) = self.relay_grace {
            return grace;
        }
        RELAY_GRACE
    }

    pub fn relay_pong_timeout(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(timeout) = self.relay_pong_timeout {
            return timeout;
        }
        RELAY_PONG_TIMEOUT
    }

    pub fn mail_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.mail_wait {
            return wait;
        }
        MAIL_WAIT
    }

    pub fn request_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.request_wait {
            return wait;
        }
        REQUEST_WAIT
    }

    pub fn carry_on_hold(&self) -> Option<Arc<Notify>> {
        #[cfg(feature = "test-hooks")]
        return self.carry_on_hold.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }
}
