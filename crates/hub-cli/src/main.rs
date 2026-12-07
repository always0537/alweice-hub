//! The `alweice-hub` executable.

mod agent;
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

#[derive(Subcommand)]
enum Command {
    /// Run the core in this terminal; Ctrl+C stops it
    Serve {
        /// Port on 127.0.0.1
        #[arg(long, env = "HUB_PORT", default_value_t = paths::DEFAULT_PORT)]
        port: u16,
        /// Folder with the web app [default: alweice-web next to this executable]
        #[arg(long, env = "HUB_WEB_DIR")]
        web_dir: Option<PathBuf>,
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Serve { port, web_dir } => serve::run(port, web_dir),
        Command::Password {
            command: PasswordCommand::Set,
        } => password::set(),
        Command::Agent { command } => agent::run(command),
    }
}
