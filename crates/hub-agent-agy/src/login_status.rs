//! On Windows agy may keep the account in the Credential Manager only, with no sign-in file.
//! Asking agy takes about 0.4 seconds.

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

pub(super) fn signed_in(env: &AgentEnv) -> bool {
    ANSWERS.signed_in(&env.home, Instant::now, || status_line(env).is_some())
}

pub(super) fn forget(home: &Path) {
    ANSWERS.forget(home);
}

pub(super) fn email(env: &AgentEnv) -> Option<String> {
    email_in(&status_line(env)?)
}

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

    fn forget(&self, home: &Path) {
        lock(&self.slots).remove(home);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `agy login --status` exits with 1 when not signed in.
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
