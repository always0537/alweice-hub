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
mod version;
mod web;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "alweice-hub",
    about = "Alweice Hub: the core and its command line"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Written here so that nobody later reads their absence as an oversight: `install`, adding to
/// PATH, replacing the installed version and `uninstall` come in the next commit of PRD-02 S2b.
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
    /// Install or remove the web app next to the installed core
    Web {
        #[command(subcommand)]
        command: web::WebCommand,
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
    // The version is not a constant: a test build reads it from a file next to the executable.
    let version: &'static str = Box::leak(version::current().into_boxed_str());
    let matches = Cli::command().version(version).get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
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
        Command::Web { command } => with_ctx(|ctx| web::run(ctx, command)),
    }
}
