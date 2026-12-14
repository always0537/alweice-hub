//! What the container tests share: a container, a hub data folder of the test's own and an
//! `Ssh` that reads an empty ssh config instead of the user's.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_ssh::testing::{Account, Sshd};
use hub_ssh::{Pinned, Ssh, parse_target};

pub struct Env {
    pub sshd: Sshd,
    pub data: tempfile::TempDir,
    _config_dir: tempfile::TempDir,
    pub config: PathBuf,
    pub ssh: Ssh,
}

impl Env {
    /// `None` (the test returns) without `HUB_TEST_SSHD_IMAGE`. The hub's key is the
    /// container's client key; `askpass` is the `alweice-hub` ssh runs for a password.
    pub fn start(askpass: PathBuf) -> Option<Env> {
        let env = Env::start_without_key(|| askpass)?;
        env.sshd.put_hub_key(env.data.path());
        Some(env)
    }

    /// [`Env::start`] with no key of the hub's yet. `askpass` is called only when the container
    /// runs (`hub_ssh::testing::hub_exe` panics when the executable was not built).
    pub fn start_without_key(askpass: impl FnOnce() -> PathBuf) -> Option<Env> {
        let sshd = Sshd::start()?;
        let data = tempfile::tempdir().unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let config = config_dir.path().join("config");
        std::fs::write(&config, "").unwrap();
        let ssh = Ssh::new(data.path().to_path_buf(), askpass()).with_config_file(config.clone());
        Some(Env {
            sshd,
            data,
            _config_dir: config_dir,
            config,
            ssh,
        })
    }

    pub fn data_dir(&self) -> &Path {
        self.data.path()
    }

    /// Probes and pins account `a`.
    pub async fn pinned(&self, a: Account) -> Pinned {
        let target = parse_target(&self.sshd.target(a)).unwrap();
        let probe = self.ssh.probe(&target).await.unwrap();
        self.ssh.pin(&probe).await.unwrap()
    }
}

/// An `alweice-hub` path for tests that never log in with a password.
pub fn no_askpass() -> PathBuf {
    PathBuf::from("alweice-hub-not-used")
}

/// Polls `check` every 200 ms for up to `within`.
pub fn eventually(within: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + within;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_string()
}
