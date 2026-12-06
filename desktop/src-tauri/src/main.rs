#![windows_subsystem = "windows"]

mod after_pid;
mod app;
mod commands;
mod core;
mod core_policy;
#[cfg(feature = "test-hooks")]
mod hooks;
mod launch;
mod shared;
mod state;
mod status;
mod tray;
mod watchdog;
mod window;

fn main() {
    app::main()
}
