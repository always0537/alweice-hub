mod viewer;

pub use viewer::{Got, Page, Viewer};

use std::sync::Arc;

use hub_base::PartEnv;
use hub_base::store::Migration;
use hub_folders::Folders;
use hub_platform::pty::{FakePtyHost, Open, Opened, PtyHost, ShellInfo};

pub fn migrations() -> Vec<Migration> {
    [
        hub_base::store::MIGRATIONS,
        hub_folders::MIGRATIONS,
        crate::MIGRATIONS,
    ]
    .concat()
}

impl crate::Deps {
    pub async fn for_test(env: &PartEnv) -> crate::Deps {
        let git = hub_folders::testing::git();
        let folders = Folders::new(env.db.clone(), Some(git), |_, _| {});
        folders.load().await;
        folders.set_poll(std::time::Duration::from_millis(50));
        folders.spawn();
        crate::Deps {
            pty: Arc::new(FakePtyHost::default()),
            folders,
        }
    }
}

pub struct Changed<F>(pub FakePtyHost, pub F);

impl<F: Fn(Opened) -> Opened + Send + Sync> PtyHost for Changed<F> {
    fn shells(&self) -> Vec<ShellInfo> {
        self.0.shells()
    }

    fn open(&self, o: &Open) -> std::io::Result<Opened> {
        self.0.open(o).map(&self.1)
    }
}
