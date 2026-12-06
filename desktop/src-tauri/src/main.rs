#![windows_subsystem = "windows"]

mod after_pid;
mod app;
mod launch;
mod shared;

fn main() {
    app::main()
}
