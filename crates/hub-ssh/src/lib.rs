//! SSH to other machines through the system OpenSSH client (`ssh`, `ssh-keygen`), run as child
//! processes, so the user's own `~/.ssh/config`, jump hosts and ssh-agent apply. Host keys and the
//! hub's own key live in `<data folder>/ssh/`; nothing under `~/.ssh` is written.
//!
//! Remote commands are fixed templates ([`RemoteCmd`]) with checked parameters, never free text.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use args::Purpose;

mod args;
mod classify;
mod config;
mod detect;
mod error;
mod find;
mod forward;
mod hostkey;
mod install;
mod remote;
mod run;
mod secret;
mod target;
#[cfg(feature = "test-hooks")]
pub mod testing;

pub use error::SshError;
pub use forward::Tunnel;
pub use remote::{RemoteCmd, RemoteOs};
pub use secret::Secret;
pub use target::{Target, parse_target};

#[cfg(test)]
mod tests;

/// The environment variable that carries the password from the hub to `alweice-hub` run as
/// ssh's askpass program; `alweice-hub` looks for it before reading arguments and prints it
/// when [`askpass_reply`] allows.
pub const ASKPASS_ENV: &str = "ALWEICE_HUB_ASKPASS_PASSWORD";

/// The alias of the machine the password is for, next to [`ASKPASS_ENV`]: see [`askpass_reply`].
pub const ASKPASS_HOST_ENV: &str = "ALWEICE_HUB_ASKPASS_HOST";

/// Whether `alweice-hub`, run by ssh as its askpass program with `prompt`, may answer with the
/// password meant for the machine `alias`. ssh names the host in its password prompts by its
/// `HostKeyAlias` (`user@alias's password: `, `(user@alias) Password: `); a jump host's ssh
/// (`ProxyJump`), which inherits the environment but not the alias, asks with another name and
/// must never get the target's password.
pub fn askpass_reply(prompt: &str, alias: &str) -> bool {
    !alias.is_empty()
        && (prompt.contains(&format!("@{alias}'s password"))
            || prompt.contains(&format!("@{alias}) ")))
}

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

/// A machine whose host key the hub has pinned: every run to it checks the key in the hub's
/// `known_hosts` under `alias`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub target: Target,
    pub alias: String,
}

/// What [`Ssh::probe`] found: the host key the machine showed (`host_key_line` is its
/// `known_hosts` line under `alias`, `fingerprint` the `SHA256:` one to show the user), and
/// whether the keys logged in. `target` is what was probed, for [`Ssh::pin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub target: Target,
    pub alias: String,
    pub key_type: String,
    pub fingerprint: String,
    pub host_key_line: String,
    pub key_works: bool,
}

/// The SSH calls, for one hub data folder. Cheap to clone (it is a few paths).
#[derive(Debug, Clone)]
pub struct Ssh {
    data_dir: PathBuf,
    /// Held while the hub's own files in `<data folder>/ssh` are read and rewritten (`known_hosts`,
    /// making the key), so machines added or connected at the same time do not undo each other.
    /// Shared by the clones; never held while ssh talks to a machine.
    files: Arc<tokio::sync::Mutex<()>>,
    askpass_exe: PathBuf,
    config_file: Option<PathBuf>,
    programs: Option<(PathBuf, PathBuf)>,
    forward_ports: Option<Arc<Mutex<VecDeque<u16>>>>,
}

impl Ssh {
    /// `data_dir` is the hub's data folder (its `ssh/` holds `known_hosts` and the hub's key);
    /// `askpass_exe` is the `alweice-hub` executable, which ssh runs to read a password.
    pub fn new(data_dir: PathBuf, askpass_exe: PathBuf) -> Ssh {
        Ssh {
            data_dir,
            files: Arc::new(tokio::sync::Mutex::new(())),
            askpass_exe,
            config_file: None,
            programs: None,
            forward_ports: None,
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

    /// The next forwards try these local ports first, one each (to make a port busy on purpose).
    #[cfg(feature = "test-hooks")]
    pub fn with_forward_ports(mut self, ports: Vec<u16>) -> Ssh {
        self.forward_ports = Some(Arc::new(Mutex::new(ports.into())));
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

    fn config_args(&self) -> Vec<OsString> {
        match &self.config_file {
            Some(path) => vec!["-F".into(), path.into()],
            None => Vec::new(),
        }
    }

    /// Where `ssh -G` says the target goes (it reads the config but does not connect).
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

    fn ssh_dir(&self) -> PathBuf {
        self.data_dir.join("ssh")
    }

    fn known_hosts(&self) -> PathBuf {
        self.ssh_dir().join("known_hosts")
    }

    fn key_file(&self) -> PathBuf {
        self.ssh_dir().join("id_ed25519")
    }

    /// `<data folder>/ssh`, made when missing (only this user may read it).
    async fn make_ssh_dir(&self) -> Result<PathBuf, SshError> {
        let dir = self.ssh_dir();
        let make = dir.clone();
        tokio::task::spawn_blocking(move || hub_platform::native().create_private_dir(&make))
            .await
            .map_err(|e| SshError::Io(e.to_string()))?
            .map_err(|e| hostkey::io_error("cannot create", &dir, e))?;
        Ok(dir)
    }

    /// The whole `ssh` argument list for a run against `alias`.
    fn args(
        &self,
        known_hosts: &Path,
        alias: &str,
        purpose: Purpose,
        destination: &str,
        remote: &str,
    ) -> Vec<OsString> {
        let key = self.key_file();
        let fixed = args::Fixed {
            config_file: self.config_file.as_deref(),
            known_hosts,
            alias,
            identity: key.is_file().then_some(key.as_path()),
        };
        args::command(&fixed, purpose, destination, remote)
    }

    /// Runs `cmd` on the pinned machine; its output when it exits 0.
    async fn remote(
        &self,
        p: &Pinned,
        purpose: Purpose,
        cmd: &RemoteCmd,
        env: &[(&str, &OsStr)],
        timeout: Duration,
    ) -> Result<Output, SshError> {
        let args = self.args(
            &self.known_hosts(),
            &p.alias,
            purpose,
            &p.target.destination(),
            &cmd.to_ssh_arg(),
        );
        let done = run::run(&self.ssh_program()?, args, env, timeout).await?;
        classify::classify(done.code, done.stdout, done.stderr)
    }

    /// Connects once, taking whatever host key the machine shows (into a temporary file, never
    /// the hub's `known_hosts`), and tries the keys. The caller shows the fingerprint and
    /// [`Ssh::pin`]s it when the user accepts it. A machine that refuses the keys is still a
    /// probe, with `key_works == false`.
    pub async fn probe(&self, t: &Target) -> Result<Probe, SshError> {
        let dir = self.make_ssh_dir().await?;
        // Lower case: ssh writes the alias into known_hosts lower-cased.
        let id = ulid::Ulid::new().to_string().to_lowercase();
        let alias = format!("alweice-{id}");
        let temp = dir.join(format!("probe-{id}"));
        let result = self.probe_into(t, &alias, &temp).await;
        let _ = tokio::fs::remove_file(&temp).await;
        result
    }

    async fn probe_into(&self, t: &Target, alias: &str, temp: &Path) -> Result<Probe, SshError> {
        let args = self.args(temp, alias, Purpose::Probe, &t.destination(), "exit");
        let done = run::run(&self.ssh_program()?, args, &[], DEFAULT_TIMEOUT).await?;
        let key_works = done.code == Some(0);
        let Some(host_key_line) = hostkey::first_line(temp).await? else {
            return Err(
                match classify::classify(done.code, done.stdout, done.stderr) {
                    Err(e) => e,
                    Ok(out) => classify::remote(Some(0), &out.stdout, &out.stderr),
                },
            );
        };
        let listing = run::run(
            &self.program("ssh-keygen")?,
            vec!["-lf".into(), temp.into()],
            &[],
            DEFAULT_TIMEOUT,
        )
        .await?;
        let listing = classify::classify(listing.code, listing.stdout, listing.stderr)?;
        let fingerprint = listing
            .stdout
            .split_whitespace()
            .find(|word| word.starts_with("SHA256:"))
            .ok_or_else(|| classify::remote(Some(0), &listing.stdout, &listing.stderr))?
            .to_string();
        Ok(Probe {
            target: t.clone(),
            alias: alias.to_string(),
            key_type: hostkey::key_type_of(&host_key_line)
                .unwrap_or_default()
                .to_string(),
            fingerprint,
            host_key_line,
            key_works,
        })
    }

    /// Puts the probed host key in the hub's `known_hosts` (replacing an earlier one for the
    /// alias); from then on every run to the machine checks it.
    pub async fn pin(&self, p: &Probe) -> Result<Pinned, SshError> {
        let _files = self.files.lock().await;
        self.make_ssh_dir().await?;
        hostkey::add(&self.known_hosts(), &p.alias, &p.host_key_line).await?;
        Ok(Pinned {
            target: p.target.clone(),
            alias: p.alias.clone(),
        })
    }

    /// Takes the alias's line out of the hub's `known_hosts`; none there is not an error.
    pub async fn forget_host_key(&self, alias: &str) -> Result<(), SshError> {
        let _files = self.files.lock().await;
        hostkey::remove(&self.known_hosts(), alias).await
    }

    /// Runs `cmd` on the pinned machine, logging in with keys. `Ok` only when it exits 0;
    /// another exit is [`SshError::Remote`]. At most `timeout` ([`DEFAULT_TIMEOUT`] unless the
    /// caller knows better); then ssh and everything it started are ended.
    pub async fn exec(
        &self,
        p: &Pinned,
        cmd: &RemoteCmd,
        timeout: Duration,
    ) -> Result<Output, SshError> {
        self.remote(p, Purpose::Exec, cmd, &[], timeout).await
    }

    /// The remote system: first the remote login shell (sh, cmd or PowerShell) from
    /// [`RemoteCmd::detect`], then `uname -sm` or the Windows build and architecture. Another
    /// system (macOS) or shell is [`SshError::Remote`] holding what the remote printed.
    pub async fn detect_os(&self, p: &Pinned) -> Result<RemoteOs, SshError> {
        self.detect(p, Purpose::Exec, &[]).await
    }

    /// [`Ssh::detect_os`] for an account that only takes a password, before the hub's key is on
    /// it: the same two questions, each logging in with `password` (see [`Ssh::install_key`]).
    pub async fn detect_os_with_password(
        &self,
        p: &Pinned,
        password: &Secret,
    ) -> Result<RemoteOs, SshError> {
        self.check_askpass_support().await?;
        let env = self.askpass_env(password, &p.alias);
        self.detect(p, Purpose::Password, &env.as_slice_refs())
            .await
    }

    /// Puts the hub's public key on the machine for the login account, logging in once with
    /// `password`. The key (`<data folder>/ssh/id_ed25519`) is made first when missing. The
    /// password goes only to the ssh child, through its environment, for `alweice-hub` to hand
    /// to ssh as its askpass program; it is never on a command line or in a file. Existing
    /// keys on the machine are kept; the hub's is added once.
    pub async fn install_key(
        &self,
        p: &Pinned,
        password: Secret,
        os: &RemoteOs,
    ) -> Result<(), SshError> {
        self.check_askpass_support().await?;
        let public = self.ensure_key().await?;
        let cmd = install::add_key_command(os, &public)?;
        let env = self.askpass_env(&password, &p.alias);
        self.remote(
            p,
            Purpose::Password,
            &cmd,
            &env.as_slice_refs(),
            DEFAULT_TIMEOUT,
        )
        .await
        .map(|_| ())
    }

    /// `SshMissing` unless this ssh is OpenSSH 8.4 or later (`SSH_ASKPASS_REQUIRE`).
    async fn check_askpass_support(&self) -> Result<(), SshError> {
        let done = run::run(
            &self.ssh_program()?,
            vec!["-V".into()],
            &[],
            DEFAULT_TIMEOUT,
        )
        .await?;
        let text = format!("{}{}", done.stderr, done.stdout);
        if install::has_askpass_require(&text) {
            Ok(())
        } else {
            Err(SshError::SshMissing)
        }
    }

    fn askpass_env(&self, password: &Secret, alias: &str) -> AskpassEnv {
        AskpassEnv(vec![
            ("SSH_ASKPASS", self.askpass_exe.clone().into_os_string()),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            (ASKPASS_ENV, password.expose().into()),
            (ASKPASS_HOST_ENV, alias.into()),
        ])
    }

    /// The hub's public key line, after making the key pair when there is none.
    async fn ensure_key(&self) -> Result<String, SshError> {
        let _files = self.files.lock().await;
        self.make_ssh_dir().await?;
        let key = self.key_file();
        let public = key.with_extension("pub");
        if !tokio::fs::try_exists(&key).await.unwrap_or(false) {
            let _ = tokio::fs::remove_file(&public).await;
            let mut args: Vec<OsString> =
                ["-q", "-t", "ed25519", "-N", "", "-C", "alweice-hub", "-f"]
                    .into_iter()
                    .map(OsString::from)
                    .collect();
            args.push(key.clone().into_os_string());
            let done = run::run(&self.program("ssh-keygen")?, args, &[], DEFAULT_TIMEOUT).await?;
            if done.code != Some(0) {
                return Err(SshError::Io(format!(
                    "ssh-keygen could not make {}: {}",
                    key.display(),
                    done.stderr.trim()
                )));
            }
            // ssh refuses a private key others can read; write it again with the permissions
            // the hub gives its own private files, whatever ssh-keygen left.
            let bytes = tokio::fs::read(&key)
                .await
                .map_err(|e| hostkey::io_error("cannot read", &key, e))?;
            let path = key.clone();
            tokio::task::spawn_blocking(move || {
                hub_platform::native().write_private_file(&path, &bytes)
            })
            .await
            .map_err(|e| SshError::Io(e.to_string()))?
            .map_err(|e| hostkey::io_error("cannot write", &key, e))?;
        }
        let line = tokio::fs::read_to_string(&public)
            .await
            .map_err(|e| hostkey::io_error("cannot read", &public, e))?;
        Ok(line.trim().to_string())
    }

    /// Opens `127.0.0.1:<local port>` here to `127.0.0.1:<remote_port>` on the machine, with
    /// `remote` running there for as long as the forward is open. `remote` must run until its
    /// stdin closes (the tunnel holds that stdin and closes it when it ends; with no terminal
    /// that is how the remote learns the client is gone). Returns once the local port answers
    /// (at most 15 seconds); a local port that cannot be used is replaced by another, three
    /// times at most, then [`SshError::ForwardFailed`]. Any other failure (keys, host key,
    /// network; a login not done in those 15 seconds is [`SshError::Timeout`]) is returned as
    /// it is.
    pub async fn forward(
        &self,
        p: &Pinned,
        remote_port: u16,
        remote: &RemoteCmd,
    ) -> Result<Tunnel, SshError> {
        let program = self.ssh_program()?;
        for _ in 0..forward::TRIES {
            let local_port = self.pick_port()?;
            let purpose = Purpose::Forward {
                local_port,
                remote_port,
            };
            let mut cmd = tokio::process::Command::new(&program);
            cmd.args(self.args(
                &self.known_hosts(),
                &p.alias,
                purpose,
                &p.target.destination(),
                &remote.to_ssh_arg(),
            ));
            // Started here, on the async worker thread: see `spawn_grouped_tied`.
            match forward::Started::spawn(cmd)?.wait_open(local_port).await {
                forward::Setup::Open(tunnel) => return Ok(*tunnel),
                forward::Setup::PortProblem => continue,
                forward::Setup::Failed(e) => return Err(e),
            }
        }
        Err(SshError::ForwardFailed)
    }

    /// The local port for the next forward: the test's ports first, then a free one.
    fn pick_port(&self) -> Result<u16, SshError> {
        if let Some(ports) = &self.forward_ports
            && let Some(port) = ports.lock().expect("forward ports").pop_front()
        {
            return Ok(port);
        }
        forward::free_port()
    }

    async fn detect(
        &self,
        p: &Pinned,
        purpose: Purpose,
        env: &[(&str, &OsStr)],
    ) -> Result<RemoteOs, SshError> {
        let first = self
            .remote(p, purpose, &RemoteCmd::detect(), env, DEFAULT_TIMEOUT)
            .await?;
        let Some(shell) = detect::shell(&first.stdout) else {
            return Err(classify::remote(
                Some(first.code),
                &first.stdout,
                &first.stderr,
            ));
        };
        let second = self
            .remote(p, purpose, &detect::question(shell), env, DEFAULT_TIMEOUT)
            .await?;
        detect::os(shell, &second.stdout).ok_or_else(|| {
            classify::remote(
                Some(second.code),
                &format!("{}{}", first.stdout, second.stdout),
                &second.stderr,
            )
        })
    }
}

/// The variables of a password login, for [`run::run`].
struct AskpassEnv(Vec<(&'static str, OsString)>);

impl AskpassEnv {
    fn as_slice_refs(&self) -> Vec<(&str, &OsStr)> {
        self.0
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect()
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
