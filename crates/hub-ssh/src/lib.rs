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

pub const ASKPASS_ENV: &str = "ALWEICE_HUB_ASKPASS_PASSWORD";

pub const ASKPASS_HOST_ENV: &str = "ALWEICE_HUB_ASKPASS_HOST";

/// ssh names the host in its prompts by `HostKeyAlias`. A jump host's ssh inherits the
/// environment but not the alias, and must never get the target's password.
pub fn askpass_reply(prompt: &str, alias: &str) -> bool {
    !alias.is_empty()
        && (prompt.contains(&format!("@{alias}'s password"))
            || prompt.contains(&format!("@{alias}) ")))
}

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub host: String,
    pub port: u16,
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub target: Target,
    pub alias: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub target: Target,
    pub alias: String,
    pub key_type: String,
    pub fingerprint: String,
    pub host_key_line: String,
    pub key_works: bool,
}

#[derive(Debug, Clone)]
pub struct Ssh {
    data_dir: PathBuf,
    files: Arc<tokio::sync::Mutex<()>>,
    askpass_exe: PathBuf,
    config_file: Option<PathBuf>,
    programs: Option<(PathBuf, PathBuf)>,
    forward_ports: Option<Arc<Mutex<VecDeque<u16>>>>,
}

impl Ssh {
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

    #[cfg(feature = "test-hooks")]
    pub fn with_config_file(mut self, path: PathBuf) -> Ssh {
        self.config_file = Some(path);
        self
    }

    #[cfg(feature = "test-hooks")]
    pub fn with_ssh_program(mut self, ssh: PathBuf, ssh_keygen: PathBuf) -> Ssh {
        self.programs = Some((ssh, ssh_keygen));
        self
    }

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

    async fn make_ssh_dir(&self) -> Result<PathBuf, SshError> {
        let dir = self.ssh_dir();
        let make = dir.clone();
        tokio::task::spawn_blocking(move || hub_platform::native().create_private_dir(&make))
            .await
            .map_err(|e| SshError::Io(e.to_string()))?
            .map_err(|e| hostkey::io_error("cannot create", &dir, e))?;
        Ok(dir)
    }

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

    pub async fn pin(&self, p: &Probe) -> Result<Pinned, SshError> {
        let _files = self.files.lock().await;
        self.make_ssh_dir().await?;
        hostkey::add(&self.known_hosts(), &p.alias, &p.host_key_line).await?;
        Ok(Pinned {
            target: p.target.clone(),
            alias: p.alias.clone(),
        })
    }

    pub async fn forget_host_key(&self, alias: &str) -> Result<(), SshError> {
        let _files = self.files.lock().await;
        hostkey::remove(&self.known_hosts(), alias).await
    }

    pub async fn exec(
        &self,
        p: &Pinned,
        cmd: &RemoteCmd,
        timeout: Duration,
    ) -> Result<Output, SshError> {
        self.remote(p, Purpose::Exec, cmd, &[], timeout).await
    }

    pub async fn detect_os(&self, p: &Pinned) -> Result<RemoteOs, SshError> {
        self.detect(p, Purpose::Exec, &[]).await
    }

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

    /// `password` goes only into the ssh child's environment, never on a command line or in a file.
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
            // ssh refuses a private key others can read.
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

    /// `remote` must run until its stdin closes: with no terminal only that tells it that the
    /// client is gone.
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
            match forward::Started::spawn(cmd)?.wait_open(local_port).await {
                forward::Setup::Open(tunnel) => return Ok(*tunnel),
                forward::Setup::PortProblem => continue,
                forward::Setup::Failed(e) => return Err(e),
            }
        }
        Err(SshError::ForwardFailed)
    }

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

struct AskpassEnv(Vec<(&'static str, OsString)>);

impl AskpassEnv {
    fn as_slice_refs(&self) -> Vec<(&str, &OsStr)> {
        self.0
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect()
    }
}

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
