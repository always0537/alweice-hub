//! The Hub's own commands (`/compact`, ...): the list the web app and the core both follow
//! (ADR-21-1). It does not depend on the kind of agent: the web app gets the list from the core
//! and parses `/<name> [args]` the same way for every entry, and the core decides what to do
//! from an entry's fields, never from its name.
//!
//! Who carries a command out is its [`Runs`]. Adding one the agent runs takes three changes: a
//! variant of [`HubCommand`], an entry in [`COMMANDS`], and each adapter's
//! [`super::LiveSession::run_command`] handling it (one that cannot answers `Rejected`); neither
//! the core nor the web app changes. One the web app runs has an entry in [`COMMANDS`] and no
//! variant: it never reaches a session, and what it does is written in the web app.

/// A command of the Hub's that the agent runs, sent to a live session with
/// [`super::LiveSession::run_command`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubCommand {
    /// Summarize the conversation to free up context, following `instruction` when given.
    Compact { instruction: Option<String> },
}

impl HubCommand {
    /// The command's name, as in [`COMMANDS`]: `compact`.
    pub fn name(&self) -> &'static str {
        match self {
            HubCommand::Compact { .. } => "compact",
        }
    }

    /// The arguments it was built with (for `compact`, the instruction).
    pub fn args(&self) -> Option<&str> {
        match self {
            HubCommand::Compact { instruction } => instruction.as_deref(),
        }
    }
}

/// Who carries a command out.
#[derive(Debug, Clone, Copy)]
pub enum Runs {
    /// The session's agent. Makes the command from its arguments, as given (trimming is the
    /// caller's).
    Agent(fn(Option<String>) -> HubCommand),
    /// The web app: it is never sent to a session.
    Web,
}

/// One entry of [`COMMANDS`]. Not serialized as a whole ([`Runs::Agent`] holds a function);
/// whoever shows the list picks the fields it makes public.
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    /// `compact`: what follows the `/`.
    pub name: &'static str,
    /// The arguments as the hint shows them: `[instructions]`; empty for a command without any.
    pub args: &'static str,
    /// What the command does, for the hint.
    pub description: &'static str,
    /// The text of the command in the queue: `Compact`.
    pub label: &'static str,
    /// What one run is called, in messages and the cancel button: `compaction`.
    pub noun: &'static str,
    /// Whether it can be taken off the queue by itself while it waits.
    pub cancellable: bool,
    /// Whether only one of it may be queued or running at a time.
    pub exclusive: bool,
    pub runs: Runs,
}

fn build_compact(args: Option<String>) -> HubCommand {
    HubCommand::Compact { instruction: args }
}

/// Every command of the Hub's: one entry for each [`HubCommand`] variant, and those the web app
/// runs. Names unique; in the order the web app shows them.
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "compact",
        args: "[instructions]",
        description: "Summarize the conversation to free up context",
        label: "Compact",
        noun: "compaction",
        cancellable: true,
        exclusive: true,
        runs: Runs::Agent(build_compact),
    },
    CommandSpec {
        name: "resume",
        args: "[search]",
        description: "Go back to an earlier conversation in this folder",
        label: "Resume",
        noun: "resume",
        cancellable: false,
        exclusive: false,
        runs: Runs::Web,
    },
    CommandSpec {
        name: "plugins",
        args: "[search]",
        description: "Choose this project's plugins",
        label: "Plugins",
        noun: "plugins",
        cancellable: false,
        exclusive: false,
        runs: Runs::Web,
    },
    CommandSpec {
        name: "reload",
        args: "",
        description: "Restart the agent so it uses changed settings",
        label: "Reload",
        noun: "reload",
        cancellable: false,
        exclusive: false,
        runs: Runs::Web,
    },
];

/// The entry named `name` exactly (case counts).
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

/// The entry of `cmd`. Every variant has one (a test holds this).
pub fn spec_of(cmd: &HubCommand) -> &'static CommandSpec {
    find(cmd.name()).expect("COMMANDS has an entry for every HubCommand")
}

/// The command as the user would type it: `/compact`, or `/compact <args>`.
pub fn text_of(cmd: &HubCommand) -> String {
    match cmd.args() {
        Some(args) => format!("/{} {args}", cmd.name()),
        None => format!("/{}", cmd.name()),
    }
}
