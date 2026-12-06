#![windows_subsystem = "windows"]

mod after_pid;
mod app;
mod core;
mod core_policy;
#[cfg(feature = "test-hooks")]
mod hooks;
mod launch;
mod shared;
mod status;
mod watchdog;

fn main() {
    app::main()
}
