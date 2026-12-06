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

/// The npm login item; `None` (with the reason in the log) when it cannot be read.
pub fn query_npm(platform: &Platform) -> Option<AutostartState> {
    match platform.autostart.query(AutostartItem::Npm) {
        Ok(state) => Some(state),
        Err(e) => {
            log::append(platform, "cli", &format!("cannot read the login item: {e}"));
            None
        }
    }
}

/// HUB_UPDATE_CHECK=off turns off checking npm for a newer version (the core's schedule and the
/// check `status` starts). It never changes where the check asks.
pub fn update_check_enabled() -> bool {
    std::env::var_os("HUB_UPDATE_CHECK").is_none_or(|v| v != "off")
}
