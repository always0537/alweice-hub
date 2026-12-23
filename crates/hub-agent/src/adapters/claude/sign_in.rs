//! Signing in with `claude auth login` (as of Claude Code 2.1.356): it prints a link, and
//! reads the code the web page shows from stdin. Given something else (part of a code, a web
//! address), it says so on stderr and reads again. It also tries to open a browser itself.

use std::path::Path;

use tokio::process::Command;

use super::Claude;
use crate::adapters::sign_in::{LINK_LIMIT, REFUSAL_LIMIT, run};
use crate::make_default_dir;
use crate::session::AgentCtx;
use crate::sign_in::{SignInError, SignInIo};

#[cfg(test)]
mod tests;

fn command(exe: &Path, home: &Path, dir: Option<&Path>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(["auth", "login"])
        .current_dir(home)
        // So the CLI does not take itself to run inside another Claude Code.
        .env_remove("CLAUDECODE");
    match dir {
        Some(dir) => cmd.env("CLAUDE_CONFIG_DIR", dir),
        // One from the environment the Hub was started in would sign in to another account.
        None => cmd.env_remove("CLAUDE_CONFIG_DIR"),
    };
    cmd
}

pub(super) async fn sign_in(ctx: AgentCtx<'_>, io: SignInIo) -> Result<(), SignInError> {
    let exe = ctx.env.find_cli(&Claude).ok_or(SignInError::CliNotFound)?;
    make_default_dir(&Claude, ctx).map_err(|_| SignInError::Start)?;
    let cmd = command(&exe, &ctx.env.home, ctx.dir);
    run(cmd, Some(REFUSAL_LIMIT), io, LINK_LIMIT).await
}
