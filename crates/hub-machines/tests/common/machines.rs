//! The machine tests' rig (`hub_machines::testing::rig`) with a core with the machines only.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use hub_base::testing::{browser, eventually, with_token};
use hub_machines::machines::Machines;
use hub_machines::testing::rig as shared;
pub use hub_machines::testing::rig::*;

use super::TestCore;

pub type Rig = shared::Rig<TestCore>;

impl MachinesCore for TestCore {
    fn rt(&self) -> &tokio::runtime::Runtime {
        &self.rt
    }

    fn data_dir(&self) -> PathBuf {
        self.core.data_dir()
    }

    fn db(&self) -> rusqlite::Connection {
        self.core.db()
    }

    fn machines(&self) -> Arc<Machines> {
        TestCore::machines(self)
    }

    fn dir(&self) -> &Path {
        self.dir.path()
    }
}

/// A core and a container ([`container`]).
pub fn rig(remote_hub: bool) -> Option<Rig> {
    let sshd = container(remote_hub)?;
    let mut c = super::start();
    let config = c.dir.path().join(SSH_CONFIG);
    std::fs::write(&config, "").unwrap();
    c.hooks_mut().ssh_config = Some(config);
    c.hooks_mut().install_base = Some(NO_RELEASE.to_string());
    Some(Rig { c, sshd })
}
