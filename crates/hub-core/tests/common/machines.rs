use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use hub_base::testing::{browser, eventually, with_token};
use hub_core::machines::{MachineRow, Machines};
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

    fn dir(&self) -> &Path {
        self.dir.path()
    }
}

pub fn rig(remote_hub: bool) -> Option<Rig> {
    let sshd = container(remote_hub)?;
    let mut c = TestCore::start(&[]);
    let config = c.dir.path().join(SSH_CONFIG);
    std::fs::write(&config, "").unwrap();
    c.ssh_config = Some(config);
    c.install_base = Some(NO_RELEASE.to_string());
    Some(Rig { c, sshd })
}

pub fn hub_id(c: &TestCore) -> String {
    let id = hub_base::store::hub_id(&c.db()).unwrap();
    id.expect("the id of the hub")
}

pub fn connect_hub_with(a: &TestCore, id: &str, b: &TestCore, features: &[&str]) {
    let hub = hub_id(b);
    let row = MachineRow {
        remote_hub_id: Some(hub.clone()),
        dedupe_key: hub,
        ..test_row(id)
    };
    let machines = TestCore::machines(a);
    let route = route_to(b.port, &b.token);
    a.rt.block_on(machines.connect_with_for_test(row, route, features));
}

pub fn connect_hub(a: &TestCore, id: &str, b: &TestCore) {
    let features = [hub_core::hub::FEATURES, &["session-teams"]].concat();
    connect_hub_with(a, id, b, &features);
}
