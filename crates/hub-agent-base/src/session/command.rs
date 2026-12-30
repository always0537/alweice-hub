#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubCommand {
    Compact { instruction: Option<String> },
}

impl HubCommand {
    pub fn name(&self) -> &'static str {
        match self {
            HubCommand::Compact { .. } => "compact",
        }
    }

    pub fn args(&self) -> Option<&str> {
        match self {
            HubCommand::Compact { instruction } => instruction.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Runs {
    Agent(fn(Option<String>) -> HubCommand),
    Web,
}

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub name: &'static str,
    pub args: &'static str,
    pub description: &'static str,
    pub label: &'static str,
    pub noun: &'static str,
    pub cancellable: bool,
    pub exclusive: bool,
    pub runs: Runs,
}

fn build_compact(args: Option<String>) -> HubCommand {
    HubCommand::Compact { instruction: args }
}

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

pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

pub fn spec_of(cmd: &HubCommand) -> &'static CommandSpec {
    find(cmd.name()).expect("COMMANDS has an entry for every HubCommand")
}

pub fn text_of(cmd: &HubCommand) -> String {
    match cmd.args() {
        Some(args) => format!("/{} {args}", cmd.name()),
        None => format!("/{}", cmd.name()),
    }
}
