//! What every part of the app shares: the platform, the data folder, the launch arguments and the
//! record in `desktop.json`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hub_core::files::{self, DesktopFile};
use hub_core::log;
use hub_platform::Platform;

use crate::launch::Launch;

pub struct Shared {
    pub platform: Arc<Platform>,
    pub data_dir: PathBuf,
    /// This executable, absolute.
    pub exe: PathBuf,
    pub launch: Launch,
    quitting: AtomicBool,
    record: Mutex<()>,
}

impl Shared {
    pub fn new(platform: Arc<Platform>, data_dir: PathBuf, exe: PathBuf, launch: Launch) -> Shared {
        Shared {
            platform,
            data_dir,
            exe,
            launch,
            quitting: AtomicBool::new(false),
            record: Mutex::new(()),
        }
    }

    pub fn log(&self, line: &str) {
        log::write_in(&self.data_dir, "desktop", line);
    }

    /// Marks the app as quitting; `false` when it already was.
    pub fn start_quitting(&self) -> bool {
        !self.quitting.swap(true, Ordering::SeqCst)
    }

    /// Reads `desktop.json` (defaults when missing), changes it and writes it back. `app` is
    /// always this executable.
    pub fn update_record(&self, change: impl FnOnce(&mut DesktopFile)) {
        let _guard = self.record.lock().unwrap_or_else(|e| e.into_inner());
        let mut record = files::read_desktop_file(&self.data_dir).unwrap_or(DesktopFile {
            app: String::new(),
            pid: None,
            started_at: None,
            port: None,
            window_open: false,
        });
        record.app = self.exe.to_string_lossy().into_owned();
        change(&mut record);
        if let Err(e) = files::write_desktop_file(&self.data_dir, &record) {
            self.log(&format!("cannot write desktop.json: {e}"));
        }
    }
}
