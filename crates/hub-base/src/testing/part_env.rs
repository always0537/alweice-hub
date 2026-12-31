use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::watch;

use super::{START, TOKEN};
use crate::bus::Bus;
use crate::clock::ManualClock;
use crate::log::Log;
use crate::{AuthState, BaseHooks, CoreConfig, Db, PartEnv};

pub fn part_env(
    data_dir: &Path,
    home: Option<PathBuf>,
    db: Db,
    hooks: BaseHooks,
) -> (PartEnv, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(START));
    let log = Log::new(data_dir);
    let config = CoreConfig {
        home,
        data_dir: data_dir.to_path_buf(),
        clock: clock.clone(),
        token: TOKEN.to_string(),
        proxy_origins: Vec::new(),
        askpass_exe: PathBuf::new(),
        computer_name: String::new(),
        search_path: None,
    };
    let env = PartEnv {
        auth: AuthState::new(0, config.clone(), db.clone(), log.clone(), hooks.clone()),
        config,
        db,
        clock: clock.clone(),
        log,
        bus: Arc::new(Bus::new()),
        closing: watch::channel(false).1,
        stop_requested: Arc::new(watch::channel(None).0),
        hooks,
    };
    (env, clock)
}
