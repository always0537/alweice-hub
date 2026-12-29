//! Named as in `tests/common` of hub-core, so a test moved from there keeps its `use` lines.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use hub_base::testing::browser;
use hub_machines::machines::Machines;
pub use hub_machines::testing::rig::*;

use super::TestCore;

impl MachinesCore for TestCore {
    fn rt(&self) -> &tokio::runtime::Runtime {
        &self.rt
    }

    fn data_dir(&self) -> PathBuf {
        self.0.data_dir()
    }

    fn db(&self) -> rusqlite::Connection {
        self.0.db()
    }

    fn machines(&self) -> Arc<Machines> {
        Arc::new(self.state().machines())
    }

    fn dir(&self) -> &Path {
        self.dir.path()
    }
}
