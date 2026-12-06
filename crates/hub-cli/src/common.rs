//! Small pieces several subcommands share.

use std::path::{Path, PathBuf};

use hub_core::{log, paths};
use hub_platform::{AutostartItem, AutostartState, DEFAULT_PORT, Platform};

pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// The full path of `hub.log`, for messages that end with "See <log>".
pub fn log_path(platform: &Platform, data_dir: &Path) -> PathBuf {
    paths::log_file(platform).unwrap_or_else(|_| data_dir.join("logs").join("hub.log"))
}

/// `run`, plus `--port <n>` unless n is the default port.
pub fn run_args(port: u16) -> Vec<String> {
    let mut args = vec!["run".to_string()];
    if port != DEFAULT_PORT {
        args.push("--port".to_string());
        args.push(port.to_string());
    }
    args
}

/// The npm login item; an error reading it is logged and treated as not registered.
pub fn query_npm(platform: &Platform) -> AutostartState {
    match platform.autostart.query(AutostartItem::Npm) {
        Ok(state) => state,
        Err(e) => {
            log::append(platform, "cli", &format!("cannot read the login item: {e}"));
            AutostartState::NotRegistered
        }
    }
}

/// The executable the npm login item runs, if one is registered.
pub fn login_item_exe(platform: &Platform) -> Option<PathBuf> {
    match query_npm(platform) {
        AutostartState::Registered { argv, .. } => argv.first().map(PathBuf::from),
        _ => None,
    }
}
