//! Start-up, the single-instance hand-over and quitting.

use std::path::PathBuf;
use std::sync::Arc;

use hub_core::time;
use hub_platform::Platform;
use tauri::{AppHandle, Manager, RunEvent};

use crate::after_pid::{self, AfterPidResult};
use crate::launch::{self, Intent};
use crate::shared::Shared;

fn panic_message(info: &std::panic::PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

fn install_panic_hook(data_dir: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        hub_core::log::write_in(
            &data_dir,
            "desktop",
            &format!("panic {}", panic_message(info)),
        );
        default(info);
    }));
}

/// What a second copy's argv asks of this one.
fn on_second_instance(app: &AppHandle, argv: Vec<String>) {
    let shared = app.state::<Arc<Shared>>().inner().clone();
    let launch = launch::parse(argv.get(1..).unwrap_or_default());
    shared.log(&format!("second instance intent={}", launch.intent.name()));
    if !launch.ignored.is_empty() {
        shared.log(&format!("ignored arguments {:?}", launch.ignored));
    }
    handle_intent(app, &shared, launch.intent);
}

fn handle_intent(app: &AppHandle, shared: &Arc<Shared>, intent: Intent) {
    match intent {
        Intent::Quit | Intent::QuitForUpdate => quit(app, shared, intent),
        Intent::Normal | Intent::Background | Intent::Resume => {}
    }
}

pub fn quit(app: &AppHandle, shared: &Arc<Shared>, intent: Intent) {
    if !shared.start_quitting() {
        return;
    }
    shared.log("quit");
    // Stopping the core may take seconds; the main thread keeps running the event loop.
    let app = app.clone();
    let shared = shared.clone();
    std::thread::spawn(move || {
        if let Some(core) = shared.core() {
            core.quit();
        }
        if intent != Intent::QuitForUpdate {
            shared.update_record(|r| {
                r.pid = None;
                r.port = None;
            });
        }
        app.exit(0);
    });
}

/// Step 5 of the start-up: this copy's record.
fn write_start_record(shared: &Shared) {
    let pid = std::process::id();
    let started_at = match shared.platform.processes.start_time(pid) {
        Some(t) => time::format_time(t),
        None => {
            shared.log("cannot read this process's start time; recording the current time");
            time::now()
        }
    };
    let background = shared.launch.intent == Intent::Background;
    shared.update_record(|r| {
        r.pid = Some(pid);
        r.started_at = Some(started_at);
        r.port = None;
        if background {
            r.window_open = false;
        }
    });
}

fn setup(app: &AppHandle, shared: &Arc<Shared>) {
    let intent = shared.launch.intent;
    if intent.is_quit() {
        shared.log(&format!("quit-not-running intent={}", intent.name()));
        std::process::exit(0);
    }
    shared.log(&format!(
        "started intent={} pid={}",
        intent.name(),
        std::process::id()
    ));
    if !shared.launch.ignored.is_empty() {
        shared.log(&format!("ignored arguments {:?}", shared.launch.ignored));
    }
    write_start_record(shared);
    let handle = app.clone();
    shared.set_listener(Box::new(move || {
        let shared = handle.state::<Arc<Shared>>();
        crate::commands::emit_state(&handle, &shared);
    }));
    let core = crate::core::start(shared.clone());
    shared.set_core(core.clone());
    crate::watchdog::start(shared.clone(), core);
}

pub fn main() {
    let platform = Arc::new(Platform::native());
    let data_dir = match hub_core::paths::data_dir(&platform) {
        Ok(dir) => dir,
        // No home folder: nowhere to log or record anything.
        Err(_) => std::process::exit(1),
    };
    install_panic_hook(data_dir.clone());
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let launch = launch::parse(&args);
    let exe = std::env::current_exe()
        .and_then(std::path::absolute)
        .unwrap_or_default();

    if let Some(after) = &launch.after_pid {
        let result = after_pid::wait_for(&platform, after, &exe, after_pid::WAIT);
        let line = match result {
            AfterPidResult::Ended => format!("after-pid {} ended", after.pid),
            AfterPidResult::Killed => format!("after-pid {} killed", after.pid),
            AfterPidResult::LeftAlone => {
                format!(
                    "after-pid {} still runs; not this app, left alone",
                    after.pid
                )
            }
        };
        hub_core::log::write_in(&data_dir, "desktop", &line);
    }

    let shared = Arc::new(Shared::new(platform, data_dir, exe, launch));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            on_second_instance(app, argv);
        }))
        .manage(shared.clone())
        .invoke_handler(tauri::generate_handler![
            crate::commands::hub_state,
            crate::commands::hub_update
        ])
        .setup({
            let shared = shared.clone();
            move |app| {
                setup(app.handle(), &shared);
                Ok(())
            }
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            shared.log(&format!("cannot start: {e}"));
            std::process::exit(1);
        }
    };
    app.run(|_app, event| {
        // Closing the last window asks to exit with no code; the app only ends through Quit,
        // whose app.exit(0) carries a code.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}
