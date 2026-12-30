//! ssh runs its `SSH_ASKPASS` program with only the prompt, never with a subcommand.

use std::io::Write;
use std::process::ExitCode;

pub fn from_env() -> Option<ExitCode> {
    std::env::var_os(hub_ssh::ASKPASS_ENV)?;
    let mut args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if args.len() > 1 && args[0] == "askpass" {
        args.remove(0);
    }
    Some(run(&args.join(" ")))
}

/// Exit code 1 makes ssh give up that login.
pub fn run(prompt: &str) -> ExitCode {
    let Ok(password) = std::env::var(hub_ssh::ASKPASS_ENV) else {
        return ExitCode::FAILURE;
    };
    let alias = std::env::var(hub_ssh::ASKPASS_HOST_ENV).unwrap_or_default();
    if !hub_ssh::askpass_reply(prompt, &alias) {
        return ExitCode::FAILURE;
    }
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{password}")
        .and_then(|()| out.flush())
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
