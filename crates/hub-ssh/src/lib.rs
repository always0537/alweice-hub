//! SSH to other machines through the system OpenSSH client (`ssh`, `ssh-keygen`), run as child
//! processes, so the user's own `~/.ssh/config`, jump hosts and ssh-agent apply. Host keys and the
//! hub's own key live in `<data folder>/ssh/`; nothing under `~/.ssh` is written.
//!
//! Remote commands are fixed templates ([`RemoteCmd`]) with checked parameters, never free text.

use std::path::PathBuf;
use std::time::Duration;

mod args;
mod classify;
mod config;
mod error;
mod find;
mod remote;
mod run;
mod secret;
mod target;
#[cfg(feature = "test-hooks")]
pub mod testing;

pub use error::SshError;
pub use remote::{RemoteCmd, RemoteOs};
pub use secret::Secret;
pub use target::{Target, parse_target};

#[cfg(test)]
mod tests;

/// How long a probe or a remote command may take unless the caller says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

/// What a remote command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Where `ssh -G` says a target goes, after the user's config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// The SSH calls, for one hub data folder. Cheap to clone (it is a few paths).
#[derive(Debug, Clone)]
pub struct Ssh {
    #[allow(dead_code)]
    data_dir: PathBuf,
    #[allow(dead_code)]
    askpass_exe: PathBuf,
    config_file: Option<PathBuf>,
    programs: Option<(PathBuf, PathBuf)>,
}

impl Ssh {
    /// `data_dir` is the hub's data folder (its `ssh/` holds `known_hosts` and the hub's key);
    /// `askpass_exe` is the `alweice-hub` executable, which ssh runs to read a password.
    pub fn new(data_dir: PathBuf, askpass_exe: PathBuf) -> Ssh {
        Ssh {
            data_dir,
            askpass_exe,
            config_file: None,
            programs: None,
        }
    }

    /// Every ssh run gets `-F <path>` instead of the user's config, and [`Ssh::config_hosts`]
    /// reads it.
    #[cfg(feature = "test-hooks")]
    pub fn with_config_file(mut self, path: PathBuf) -> Ssh {
        self.config_file = Some(path);
        self
    }

    /// Runs these instead of the `ssh` and `ssh-keygen` found on this machine.
    #[cfg(feature = "test-hooks")]
    pub fn with_ssh_program(mut self, ssh: PathBuf, ssh_keygen: PathBuf) -> Ssh {
        self.programs = Some((ssh, ssh_keygen));
        self
    }

    fn program(&self, name: &str) -> Result<PathBuf, SshError> {
        if let Some((ssh, keygen)) = &self.programs {
            return Ok(if name == "ssh" { ssh } else { keygen }.clone());
        }
        find::find_program(
            name,
            hub_platform::system_openssh_dir().as_deref(),
            std::env::var_os("PATH").as_deref(),
        )
        .ok_or(SshError::SshMissing)
    }

    fn ssh_program(&self) -> Result<PathBuf, SshError> {
        self.program("ssh")
    }

    /// The `Host` names of the user's ssh config (`~/.ssh/config`), without patterns, in order;
    /// `Include`d files are not read. Nothing when there is no config.
    pub fn config_hosts(&self) -> Vec<String> {
        let path = match &self.config_file {
            Some(path) => path.clone(),
            None => match hub_platform::native().home_dir() {
                Ok(home) => home.join(".ssh").join("config"),
                Err(_) => return Vec::new(),
            },
        };
        config::read_hosts(&path)
    }

    fn config_args(&self) -> Vec<std::ffi::OsString> {
        match &self.config_file {
            Some(path) => vec!["-F".into(), path.into()],
            None => Vec::new(),
        }
    }

    /// Where the target really goes (`ssh -G`, which reads the config but does not connect).
    pub async fn resolve(&self, t: &Target) -> Result<Resolved, SshError> {
        let mut args = self.config_args();
        args.push("-G".into());
        args.push("--".into());
        args.push(t.destination().into());
        let done = run::run(&self.ssh_program()?, args, &[], DEFAULT_TIMEOUT).await?;
        let out = classify::classify(done.code, done.stdout, done.stderr)?;
        parse_resolved(&out.stdout)
            .ok_or_else(|| classify::remote(Some(0), &out.stdout, &out.stderr))
    }
}

/// The `hostname`, `port` and `user` lines of `ssh -G`.
fn parse_resolved(text: &str) -> Option<Resolved> {
    let mut host = None;
    let mut port = None;
    let mut user = None;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(' ') else {
            continue;
        };
        match key {
            "hostname" => host = Some(value.trim().to_string()),
            "port" => port = value.trim().parse::<u16>().ok(),
            "user" => user = Some(value.trim().to_string()),
            _ => {}
        }
    }
    Some(Resolved {
        host: host?,
        port: port?,
        user: user?,
    })
}
