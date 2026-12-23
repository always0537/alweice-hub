//! Signing in with `agy login --no-browser` (as of agy 1.6.3): it prints a link, and reads the
//! code the web page shows from stdin.

use std::path::Path;

use tokio::process::Command;

use super::Agy;
use crate::adapters::sign_in::{LINK_LIMIT, run};
use crate::make_default_dir;
use crate::session::AgentCtx;
use crate::sign_in::{SignInError, SignInIo};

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
    // agy ends on any code it cannot use, so there is no sentence to look for.
    run(command(&exe, &ctx.env.home), None, io, LINK_LIMIT).await
}
