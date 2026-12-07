//! The `alweice-hub` executable.
//!
//! On Windows it carries a manifest (`build.rs`) that asks for no console when nothing started it
//! from one, so the core runs in the background without a window. There is deliberately no
//! second, windowless executable (`alweice-hubw.exe`): ADR-009 chose the manifest. Written here so
//! that nobody later reads its absence as an oversight.

mod agent;
mod autostart;
mod config;
mod manage;
mod password;
mod paths;
mod serve;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "alweice-hub",
    version,
    about = "Alweice Hub: the core and its command line"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Written here so that nobody later reads their absence as an oversight: `install`, adding to
/// PATH, replacing the installed version, `web install`, `web uninstall`, `uninstall` and the
/// lock those four take (`install.lock`) come in a later stage (PRD-02 S2), not with
/// `start`/`stop`/`status`/`config`.
#[derive(Subcommand)]
enum Command {
    /// Run the core in this terminal; Ctrl+C stops it
    Serve {
        /// Port on 127.0.0.1 [default: the port setting, 7800 unless changed]
        #[arg(long, env = "HUB_PORT")]
        port: Option<u16>,
        /// Folder with the web app [default: alweice-web next to this executable]
        #[arg(long, env = "HUB_WEB_DIR")]
        web_dir: Option<PathBuf>,
        /// Data folder [default: HUB_DATA_DIR, otherwise ~/.alweice-hub]
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    /// Start the core in the background
    Start,
    /// Stop the core running in the background
    Stop,
    /// Stop the core, then start it again
    Restart,
    /// Show the version, whether the core runs, the port, login start and the web app
    Status {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Show or change settings (autostart, port)
    Config {
        #[command(subcommand)]
        command: config::ConfigCommand,
    },
    /// The web app password
    Password {
        #[command(subcommand)]
        command: PasswordCommand,
    },
    /// Register and manage agents (through the running core)
    Agent {
        #[command(subcommand)]
        command: agent::AgentCommand,
    },
}

#[derive(Subcommand)]
enum PasswordCommand {
    /// Set or change the web app password; signs out every browser
    Set,
}

/// Runs `f` with the data folder (`HUB_DATA_DIR`, otherwise `~/.alweice-hub`).
fn with_ctx(f: impl FnOnce(&autostart::Ctx) -> ExitCode) -> ExitCode {
    let platform = hub_platform::native();
    match paths::data_dir(&*platform) {
        Ok(dir) => f(&autostart::Ctx::new(&*platform, dir)),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Serve {
            port,
            web_dir,
            data_dir,
        } => serve::run(port, web_dir, data_dir),
        Command::Start => with_ctx(manage::start),
        Command::Stop => with_ctx(manage::stop),
        Command::Restart => with_ctx(manage::restart),
        Command::Status { json } => with_ctx(|ctx| manage::status(ctx, json)),
        Command::Config { command } => with_ctx(|ctx| config::run(ctx, command)),
        Command::Password {
            command: PasswordCommand::Set,
        } => password::set(),
        Command::Agent { command } => agent::run(command),
    }
}
