//! `alweice-hub askpass` (hidden): what ssh runs as its `SSH_ASKPASS` when the core logs in
//! with a password once (`hub_ssh::Ssh::install_key`). ssh gives an askpass program only the
//! prompt, never a subcommand, so `main` checks the password variable before reading any
//! argument; the subcommand runs the same code, to try it by hand.

use std::io::Write;
use std::process::ExitCode;

/// The answer when the password variable is set, whatever the arguments are: the prompt is
/// ssh's one argument, or the words after `askpass` when run by hand.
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

/// Prints the password and a line end when `prompt` asks for the machine it is meant for
/// (`hub_ssh::askpass_reply`); otherwise exits 1 and prints nothing, which makes ssh give up
/// that login.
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
