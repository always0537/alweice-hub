//! The machine tests' rig (`hub_machines::testing::rig`) with the whole core.

use std::path::PathBuf;
use std::sync::Arc;

pub use hub_base::testing::{browser, eventually, with_token};
use hub_core::machines::Machines;
use hub_machines::testing::rig as shared;
pub use hub_machines::testing::rig::*;

use super::TestCore;

pub type Rig = shared::Rig<TestCore>;

impl MachinesCore for TestCore {
    fn rt(&self) -> &tokio::runtime::Runtime {
        &self.rt
    }

    fn data_dir(&self) -> PathBuf {
        TestCore::data_dir(self)
    }

    fn db(&self) -> rusqlite::Connection {
        TestCore::db(self)
    }

    fn machines(&self) -> Arc<Machines> {
        TestCore::machines(self)
    }

    fn ssh_config(&self) -> PathBuf {
        self.ssh_config.clone().unwrap()
    }
}

/// A core and a container ([`container`]).
pub fn rig(remote_hub: bool) -> Option<Rig> {
    let sshd = container(remote_hub)?;
    let mut c = TestCore::start(&[]);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.ssh_config = Some(config);
    c.install_base = Some(NO_RELEASE.to_string());
    Some(Rig { c, sshd })
}
