mod agent;
mod askpass;
mod autostart;
mod config;
mod install;
mod licenses;
mod manage;
mod password;
mod paths;
mod serve;
mod terminal;
mod uninstall;
mod update;
mod update_check;
mod update_result;
mod version;
mod web;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgGroup, CommandFactory, FromArgMatches, Parser, Subcommand};
use hub_client::version::Version;

use crate::terminal::Outside;
use crate::update::{Order, Step};
use crate::update_result::By;

#[derive(Parser)]
#[command(
    name = "alweice-hub",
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
    /// Show or change settings (autostart, port, update-check, proxy-origins)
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
    /// Update to the latest release (downloads it and checks its signature first)
    #[command(group = ArgGroup::new("step").args(["prepare", "prepared"]).requires("record"))]
    #[command(group = ArgGroup::new("record").args(["background", "result_file"]))]
    Update {
        /// Also write how the update goes to this file (`update-result.json`)
        #[arg(long, hide = true)]
        result_file: Option<PathBuf>,
        /// Start `update --result-file <data folder>/update-result.json` apart from the core, so
        /// that it outlives the core it stops, and print the first thing it writes there
        #[arg(long, hide = true, conflicts_with = "result_file")]
        background: bool,
        /// Put back an update that was cut off, and say so in update-result.json
        #[arg(long, hide = true, conflicts_with_all = ["result_file", "background"])]
        recover: bool,
        /// Only download the new version, check it and keep it in the data folder (with
        /// `--background` or `--result-file`)
        #[arg(long, hide = true, conflicts_with_all = ["recover", "prepared"])]
        prepare: bool,
        /// Check and install the version `--prepare` left in the data folder (with `--background`
        /// or `--result-file`)
        #[arg(long, hide = true, conflicts_with = "recover", value_name = "VERSION")]
        #[arg(value_parser = update::parse_version)]
        prepared: Option<Version>,
        /// Who asked for it, for update-result.json (with `--prepare` or `--prepared`)
        #[arg(long, hide = true, requires = "step")]
        by: Option<By>,
    },
    /// Print the license of Alweice Hub and those of the open-source packages in it
    Licenses,
    /// Stop the core and remove it, its login start and its PATH entry; the data stays
    Uninstall {
        /// Also delete the data folder (database, settings, logs)
        #[arg(long)]
        purge: bool,
    },
    /// Install this executable into the data folder (run by the install scripts)
    #[command(hide = true)]
    Install {
        /// Port on 127.0.0.1 (1-65535), or auto: the first free one from 7800 to 7899
        /// [default: 7800]
        #[arg(long, value_parser = install::parse_port)]
        port: Option<install::PortArg>,
        #[arg(long)]
        with_web: bool,
        /// Run by `alweice-hub update`, which holds the install lock. Older versions' `update`
        /// run this: never rename it or change its meaning.
        #[arg(long)]
        update: bool,
        /// The web app archive `update` downloaded and checked (with `--update` only; same rule)
        #[arg(long, requires = "update")]
        web_archive: Option<PathBuf>,
        /// Where to write how a failed `--update` ended, for the `update` that runs this
        /// (with `--update` only; same rule)
        #[arg(long, hide = true, requires = "update")]
        result_file: Option<PathBuf>,
    },
    /// Print the password ssh asked for (run by ssh as its SSH_ASKPASS)
    #[command(hide = true)]
    Askpass {
        /// The prompt ssh shows
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        prompt: Vec<String>,
    },
    /// Delete a folder or a file in bin once a process has exited (started by uninstall and
    /// update on Windows)
    #[command(hide = true)]
    Cleanup {
        #[arg(long)]
        wait: u32,
        path: PathBuf,
    },
    /// Run a command of this executable with its output in a file (run by commands that stop the
    /// Hub in a terminal or a conversation of that Hub)
    #[command(hide = true)]
    Apart {
        /// Where the output goes; the exit code goes to <OUTPUT>.code
        #[arg(long)]
        output: PathBuf,
        /// The command and its options
        #[arg(last = true, required = true)]
        args: Vec<OsString>,
    },
}

#[derive(Subcommand)]
enum PasswordCommand {
    /// Set or change the web app password; signs out every browser
    Set,
}

impl Command {
    fn outside(&self) -> Option<Outside> {
        match self {
            Command::Restart => Some(Outside::Restart),
            Command::Uninstall { .. } => Some(Outside::Uninstall),
            Command::Install { update: false, .. } => Some(Outside::Install),
            Command::Update {
                result_file: None,
                background: false,
                recover: false,
                ..
            } => Some(Outside::Update),
            _ => None,
        }
    }
}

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
    if let Some(code) = askpass::from_env() {
        return code;
    }
    let version: &'static str = Box::leak(version::current().into_boxed_str());
    let matches = Cli::command().version(version).get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    let outside = cli.command.outside();
    match cli.command {
        Command::Serve {
            port,
            web_dir,
            data_dir,
        } => serve::run(port, web_dir, data_dir),
        Command::Start => with_ctx(manage::start),
        Command::Stop => with_ctx(manage::stop),
        Command::Restart => with_ctx(|ctx| terminal::outside(ctx, outside, manage::restart)),
        Command::Status { json } => with_ctx(|ctx| manage::status(ctx, json)),
        Command::Config { command } => with_ctx(|ctx| config::run(ctx, command)),
        Command::Password {
            command: PasswordCommand::Set,
        } => password::set(),
        Command::Agent { command } => agent::run(command),
        Command::Web { command } => with_ctx(|ctx| web::run(ctx, command)),
        Command::Update {
            result_file,
            background,
            recover,
            prepare,
            prepared,
            by,
        } => {
            let step = match prepared {
                Some(version) => Step::Install(version),
                None if prepare => Step::Prepare,
                None => Step::Whole,
            };
            let by = by.unwrap_or_default();
            let order = Order { step, by };
            if background {
                with_ctx(|ctx| update::background(ctx, order))
            } else if recover {
                with_ctx(update::recover)
            } else {
                with_ctx(
                    |ctx| match outside.and_then(|_| terminal::hub_around(ctx)) {
                        Some(around) => update::run_outside(ctx, around),
                        None => update::run(ctx, result_file.as_deref(), order),
                    },
                )
            }
        }
        Command::Licenses => licenses::print(),
        Command::Uninstall { purge } => {
            with_ctx(|ctx| terminal::outside(ctx, outside, |ctx| uninstall::run(ctx, purge)))
        }
        Command::Install {
            port,
            with_web,
            update,
            web_archive,
            result_file,
        } => with_ctx(|ctx| {
            terminal::outside(ctx, outside, |ctx| {
                install::run(ctx, port, with_web, update, web_archive, result_file)
            })
        }),
        Command::Askpass { prompt } => askpass::run(&prompt.join(" ")),
        Command::Cleanup { wait, path } => uninstall::cleanup(&*hub_platform::native(), wait, path),
        Command::Apart { output, args } => with_ctx(|ctx| terminal::apart(ctx, &output, &args)),
    }
}

#[cfg(test)]
mod tests;
