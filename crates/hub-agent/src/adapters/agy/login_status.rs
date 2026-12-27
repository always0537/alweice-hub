//! Whether agy is signed in, and as whom, as `agy login --status` says.
//!
//! A sign-in file settles it without running agy, which would cost every list of agents about
//! 0.4 seconds. Without one agy is asked: on Windows it may keep the account in the Credential
//! Manager only. What it says is kept for [`KEEP`] per home folder, a failure included.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hub_agent_base::AgentEnv;
use hub_agent_base::account::clean_email;

use super::{Agy, token_files};

#[cfg(test)]
mod tests;

const STATUS_ARGS: [&str; 2] = ["login", "--status"];

const LIMIT: Duration = Duration::from_secs(5);

const KEEP: Duration = Duration::from_secs(30);

static ANSWERS: LazyLock<Answers> = LazyLock::new(Answers::default);

/// Whether the account of `env`'s home folder is signed in. Blocks for up to [`LIMIT`].
pub(super) fn signed_in(env: &AgentEnv) -> bool {
    ANSWERS.signed_in(&env.home, Instant::now, || status_line(env).is_some())
}

/// Forgets what agy said about `home`. Never waits for an agy that is running.
pub(super) fn forget(home: &Path) {
    ANSWERS.forget(home);
}

/// The e-mail of the account signed in, asked each time. Blocks for up to [`LIMIT`].
pub(super) fn email(env: &AgentEnv) -> Option<String> {
    email_in(&status_line(env)?)
}

/// What agy said about one home folder, and when. Its lock is held while agy runs, so checks
/// at the same time wait for that one answer.
type Slot = Arc<Mutex<Option<(Instant, bool)>>>;

#[derive(Default)]
struct Answers {
    slots: Mutex<HashMap<PathBuf, Slot>>,
}

impl Answers {
    fn signed_in(
        &self,
        home: &Path,
        now: impl Fn() -> Instant,
        ask: impl FnOnce() -> bool,
    ) -> bool {
        if token_files(home).iter().any(|file| file.exists()) {
            return true;
        }
        let slot = lock(&self.slots)
            .entry(home.to_path_buf())
            .or_default()
            .clone();
        let mut kept = lock(&slot);
        if let Some((at, answer)) = *kept
            && now().duration_since(at) < KEEP
        {
            return answer;
        }
        let answer = ask();
        *kept = Some((now(), answer));
        answer
    }

    /// Takes the slot out rather than emptying it: emptying would wait for a running agy, and
    /// that agy's answer, from before the change, would then be kept.
    fn forget(&self, home: &Path) {
        lock(&self.slots).remove(home);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The line `agy login --status` prints when signed in; `None` when it is not (exit code 1),
/// when there is no agy, or when it fails or takes longer than [`LIMIT`].
fn status_line(env: &AgentEnv) -> Option<String> {
    let agy = env.find_cli(&Agy)?;
    hub_platform::first_line(status_command(&agy, &env.home), LIMIT)
}

fn status_command(agy: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(agy);
    cmd.args(STATUS_ARGS)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .current_dir(home);
    cmd
}

/// The e-mail in `Signed in as user@example.com (Google OAuth).` (agy 1.6.3).
fn email_in(line: &str) -> Option<String> {
    let (email, _) = line.strip_prefix("Signed in as ")?.split_once(" (")?;
    clean_email(email)
}
