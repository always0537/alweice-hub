//! The npm copy steps aside when the desktop app is installed: both would use the same port and
//! data folder.

use std::path::Path;

use hub_core::{files, log};
use hub_platform::Platform;

use crate::out::err;

pub const REFUSAL: &str =
    "This machine has the Alweice Hub desktop app. Only one kind can be installed.
- To keep the desktop app: npm uninstall -g @alweice0537/alweice-hub
  (the desktop app has its own alweice-hub command)
- To use this npm version instead: uninstall the desktop app first";

/// `Some(exit code)` when this copy must not run. `run` (what the login item starts) writes to
/// the log instead of printing the refusal. The recorded app is only checked for existence.
pub fn refuse_if_desktop(platform: &Platform, data_dir: &Path, is_run: bool) -> Option<i32> {
    let record = files::read_desktop_file(data_dir)?;
    if Path::new(&record.app).exists() {
        if is_run {
            log::append(platform, "cli", "desktop app present; not starting");
        } else {
            err(REFUSAL);
        }
        return Some(1);
    }
    let path = files::desktop_file_path(data_dir);
    let _ = files::remove_desktop_file(data_dir);
    let message = format!(
        "The desktop app recorded in {} is gone; using this npm copy.",
        path.display()
    );
    if is_run {
        log::append(platform, "cli", &message);
    } else {
        err(&message);
    }
    None
}
