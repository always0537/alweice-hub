use std::sync::Arc;

use async_trait::async_trait;
use hub_base::PartEnv;
use hub_base::store::Migration;
use tokio::sync::mpsc::unbounded_channel;

use crate::{Deps, FoldersHere};

pub fn migrations() -> Vec<Migration> {
    [
        hub_base::store::MIGRATIONS,
        hub_machines::MIGRATIONS,
        hub_teams::MIGRATIONS,
        crate::MIGRATIONS,
    ]
    .concat()
}

#[derive(Default)]
pub struct FakeFolders {
    pub never_answers: bool,
}

#[async_trait]
impl FoldersHere for FakeFolders {
    async fn check(&self, folder: &str) -> Result<String, String> {
        if self.never_answers {
            std::future::pending::<()>().await;
        }
        match folder.contains("missing") {
            true => Err("That folder does not exist.".to_string()),
            false => Ok(folder.trim_end_matches('/').to_string()),
        }
    }
}

impl Deps {
    pub async fn for_test(env: &PartEnv) -> Deps {
        let machines = hub_machines::Deps::for_test(env);
        let machines = hub_machines::assemble(env, machines, Default::default());
        let machines = machines.await.unwrap_or_else(|e| panic!("{e}")).state;
        let teams = hub_teams::Deps {
            machines: machines.clone(),
        };
        let teams = hub_teams::assemble(env, teams, Default::default());
        let teams = teams.await.unwrap_or_else(|e| panic!("{e}")).state;
        Deps {
            machines,
            teams,
            folders: Arc::new(FakeFolders::default()),
            notices: unbounded_channel().0,
        }
    }
}
