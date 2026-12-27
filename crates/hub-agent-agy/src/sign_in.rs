//! Signing in with `agy login --no-browser` (as of agy 1.6.3): it prints a link, and reads the
//! code the web page shows from stdin.

use std::path::Path;

use hub_agent_base::adapters::sign_in::{LINK_LIMIT, run};
use hub_agent_base::make_default_dir;
use hub_agent_base::session::AgentCtx;
use hub_agent_base::sign_in::{SignInError, SignInIo};
use tokio::process::Command;

use super::Agy;

#[cfg(test)]
mod tests;

fn command(exe: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(["login", "--no-browser"])
        .current_dir(home)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    cmd
}

pub(super) async fn sign_in(ctx: AgentCtx<'_>, io: SignInIo) -> Result<(), SignInError> {
    let exe = ctx.env.find_cli(&Agy).ok_or(SignInError::CliNotFound)?;
    make_default_dir(&Agy, ctx).map_err(|_| SignInError::Start)?;
    // agy ends on any code it cannot use, so it never waits for another.
    run(command(&exe, &ctx.env.home), None, io, LINK_LIMIT).await
}
