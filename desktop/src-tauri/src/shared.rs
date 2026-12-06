//! What every part of the app shares: the platform, the data folder, the launch arguments, the
//! app's state and the record in `desktop.json`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use hub_core::files::{self, DesktopFile};
use hub_core::log;
use hub_platform::{AutostartItem, AutostartState, Platform};

use crate::core::CoreHandle;
use crate::launch::Launch;
use crate::state::{CoreView, HubState};
use crate::status::{Kind, Status};

type Listener = Box<dyn Fn() + Send + Sync>;

pub struct Shared {
    pub platform: Arc<Platform>,
    pub data_dir: PathBuf,
    /// This executable, absolute.
    pub exe: PathBuf,
    pub launch: Launch,
    pub status: Status,
    core: OnceLock<CoreHandle>,
    on_change: OnceLock<Listener>,
    quitting: AtomicBool,
    /// The taskbar colour the tray icon was made for: 0 not yet, 1 dark, 2 light.
    tray_light: AtomicU8,
    record: Mutex<()>,
    wake: Mutex<Sender<()>>,
    wake_rx: Mutex<Option<Receiver<()>>>,
}

impl Shared {
    pub fn new(platform: Arc<Platform>, data_dir: PathBuf, exe: PathBuf, launch: Launch) -> Shared {
        let (wake, wake_rx) = channel();
        Shared {
            platform,
            data_dir,
            exe,
            launch,
            status: Status::new(),
            core: OnceLock::new(),
            on_change: OnceLock::new(),
            quitting: AtomicBool::new(false),
            tray_light: AtomicU8::new(0),
            record: Mutex::new(()),
            wake: Mutex::new(wake),
            wake_rx: Mutex::new(Some(wake_rx)),
        }
    }

    pub fn log(&self, line: &str) {
        log::write_in(&self.data_dir, "desktop", line);
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    /// Marks the app as quitting; `false` when it already was.
    pub fn start_quitting(&self) -> bool {
        !self.quitting.swap(true, Ordering::SeqCst)
    }

    /// Records the taskbar colour the icon now shows; returns the one it showed before.
    pub fn swap_tray_light(&self, light: bool) -> Option<bool> {
        match self
            .tray_light
            .swap(if light { 2 } else { 1 }, Ordering::SeqCst)
        {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    pub fn set_core(&self, core: CoreHandle) {
        let _ = self.core.set(core);
    }

    pub fn core(&self) -> Option<&CoreHandle> {
        self.core.get()
    }

    /// Called after every state change (the window and the tray menu follow it).
    pub fn set_listener(&self, listener: Listener) {
        let _ = self.on_change.set(listener);
    }

    pub fn hub_state(&self) -> HubState {
        let at_login = matches!(
            self.platform.autostart.query(AutostartItem::Desktop),
            Ok(AutostartState::Registered { .. })
        );
        HubState {
            kind: self.status.kind(),
            core: CoreView {
                version: hub_core::version().to_string(),
                api: hub_core::API,
                port: self.status.port(),
                at_login,
            },
            log: hub_core::paths::log_file_in(&self.data_dir)
                .to_string_lossy()
                .into_owned(),
            update: None,
        }
    }

    pub fn set_kind(&self, kind: Kind) {
        if self.status.set_kind(kind) {
            self.log(&format!("state {}", kind.name()));
            self.changed();
        }
    }

    pub fn changed(&self) {
        if let Some(listener) = self.on_change.get() {
            listener();
        }
    }

    pub fn core_bound(&self, port: u16) {
        self.status.core_bound(port);
        self.update_record(|r| r.port = Some(port));
        self.log(&format!("core listening port={port}"));
        self.changed();
        self.wake_watchdog();
    }

    /// The core thread sets the new kind right after, which tells the window.
    pub fn core_unbound(&self) -> (bool, Option<std::time::Duration>) {
        self.status.core_unbound()
    }

    /// Makes the watchdog probe now rather than at its next tick.
    pub fn wake_watchdog(&self) {
        let _ = self.wake.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }

    pub fn take_wake_receiver(&self) -> Option<Receiver<()>> {
        self.wake_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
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
