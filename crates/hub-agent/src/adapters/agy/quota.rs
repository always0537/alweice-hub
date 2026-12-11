//! agy's account quota, read once by running `agy -p /usage --output-format json` in an empty
//! folder and reading the JSON line it prints.
//!
//! ported from orca src/main/rate-limits/providers/antigravity/antigravity-usage-command.ts
//! (arguments, environment, 30 s, 512 KB), antigravity-usage-response.ts
//! (parseAntigravityUsageEnvelope, didRunModelTurn, readAntigravityErrorEnvelope) and
//! antigravity-usage-error.ts (classifyAntigravityUsageFailure, stderrShowsInteractiveSignIn,
//! formatAgyErrorForDisplay)

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use hub_platform::ProcessGroup;
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use super::{Agy, token_file};
use crate::adapters::rfc3339;
use crate::quota::{BoxFuture, Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow, mask};
use crate::{AgentEnv, AgentKind, cli_not_found_hint};

#[cfg(test)]
mod tests;

pub(super) struct AgyQuota;

pub(super) static AGY_QUOTA: AgyQuota = AgyQuota;

/// The whole command: no shell, nothing taken from outside.
const ARGS: [&str; 6] = [
    "-p",
    "/usage",
    "--output-format",
    "json",
    "--print-timeout",
    "20s",
];
/// How long the command may take before it and everything it started are killed.
const TIMEOUT: Duration = Duration::from_secs(30);
/// How much of stdout and of stderr is kept; the rest is read and dropped.
const OUTPUT_LIMIT: usize = 512 * 1024;
/// `reset_time`s before 1971-01-01T00:00:00Z mean "no reset time".
const EARLIEST_RESET: i64 = 31_536_000;

const UNEXPECTED_OUTPUT: &str = "unexpected usage output";
const INTERACTIVE_SIGN_IN: &str = "Authentication required. Please visit the URL";
/// What agy prints when signed out (orca `SIGNED_OUT_PHRASES`), matched in lower case.
const SIGNED_OUT_PHRASES: [&str; 12] = [
    "not logged into antigravity",
    "not logged in",
    "not signed in",
    "not authenticated",
    "not-authenticated",
    "unauthenticated",
    "run agy login",
    "please sign in",
    "please log in",
    "sign in to antigravity",
    "no credentials",
    "authentication required",
];

impl QuotaReader for AgyQuota {
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        _dir: Option<&'a Path>,
        probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>> {
        Box::pin(run_usage(env, probe_dir, TIMEOUT))
    }

    fn needs_cli(&self) -> bool {
        true
    }

    fn reads_after_turn(&self) -> bool {
        true
    }

    fn sign_in_file(&self, home: &Path) -> Option<PathBuf> {
        Some(token_file(home))
    }
}

/// Kills the process group when dropped: on success, error, time-out, or when the future
/// running the command is dropped. Killing a group that has already ended is not an error.
struct KillOnDrop(ProcessGroup);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill();
    }
}

/// Runs `agy -p /usage` once in `probe_dir` (made when missing) and classifies what it
/// printed. Gives up after `timeout`, killing it and everything it started.
async fn run_usage(
    env: &AgentEnv,
    probe_dir: &Path,
    timeout: Duration,
) -> Result<Quota, QuotaError> {
    let Some(exe) = env.find_cli(&Agy) else {
        return Err(QuotaError::unavailable(mask(&cli_not_found_hint(
            Agy.executable(),
        ))));
    };
    if let Err(e) = std::fs::create_dir_all(probe_dir) {
        return Err(QuotaError::unavailable(mask(&format!(
            "couldn't make {}: {e}",
            probe_dir.display()
        ))));
    }
    let mut cmd = Command::new(exe);
    cmd.args(ARGS)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .current_dir(probe_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, group) = hub_platform::spawn_grouped(cmd)
        .map_err(|e| QuotaError::unavailable(mask(&format!("couldn't run agy: {e}"))))?;
    let _kill = KillOnDrop(group);

    let (stdout_pipe, stderr_pipe) = (child.stdout.take(), child.stderr.take());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let finished = tokio::time::timeout(timeout, async {
        let ((), (), status) = tokio::join!(
            read_capped(stdout_pipe, &mut stdout),
            read_capped(stderr_pipe, &mut stderr),
            child.wait(),
        );
        status
    })
    .await;
    let (exit, timed_out) = match finished {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => {
            return Err(QuotaError::unavailable(mask(&format!(
                "couldn't run agy: {e}"
            ))));
        }
        Err(_) => (None, true),
    };
    classify_output(
        &String::from_utf8_lossy(&stdout),
        &String::from_utf8_lossy(&stderr),
        exit,
        timed_out,
    )
}

/// Reads `pipe` to its end, keeping the first [`OUTPUT_LIMIT`] bytes in `kept`. The rest is
/// read too, so the process never blocks on a full pipe. A read error ends it.
async fn read_capped(pipe: Option<impl AsyncRead + Unpin>, kept: &mut Vec<u8>) {
    let Some(mut pipe) = pipe else {
        return;
    };
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let room = OUTPUT_LIMIT.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
    }
}

/// The JSON objects among `text`'s lines (a line that, trimmed, starts with `{`).
fn json_lines(text: &str) -> impl Iterator<Item = Map<String, Value>> + '_ {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .filter_map(|line| match serde_json::from_str(line) {
            Ok(Value::Object(object)) => Some(object),
            _ => None,
        })
}

/// Whether a line of agy's output shows that it ran a model turn rather than `/usage`.
fn ran_model_turn(line: &Map<String, Value>) -> bool {
    line.get("num_turns")
        .and_then(Value::as_f64)
        .is_some_and(|n| n > 0.0)
        || line
            .get("denied_actions")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        || line
            .get("conversation_id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
}

/// The successful `usage` answer among stdout's lines.
fn usage_envelope(stdout: &str) -> Option<Map<String, Value>> {
    json_lines(stdout).find(|line| {
        line.get("status").and_then(Value::as_str) == Some("SUCCESS")
            && line
                .get("command")
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                == Some("usage")
    })
}

/// What one run of `agy -p /usage` printed, as a [`Quota`] or the reason there is none. The
/// first rule that applies decides (orca `classifyAntigravityUsageFailure`).
fn classify_output(
    stdout: &str,
    stderr: &str,
    exit: Option<i32>,
    timed_out: bool,
) -> Result<Quota, QuotaError> {
    if json_lines(stdout).any(|line| ran_model_turn(&line)) {
        return Err(QuotaError::unavailable("usage ran a model turn"));
    }
    if usage_envelope(stdout).is_some() {
        return parse_usage_output(stdout);
    }
    let both = format!("{stdout}\n{stderr}");
    if let Some(error) = agy_error(&both) {
        return Err(error);
    }
    if stderr.contains(INTERACTIVE_SIGN_IN) {
        return Err(QuotaError::NotSignedIn);
    }
    let lower = both.to_lowercase();
    if SIGNED_OUT_PHRASES.iter().any(|p| lower.contains(p)) {
        return Err(QuotaError::NotSignedIn);
    }
    let reported = json_lines(stdout)
        .filter(|line| line.get("status").and_then(Value::as_str) == Some("ERROR"))
        .filter_map(|line| line.get("error").and_then(Value::as_str).map(mask))
        .find(|message| !message.is_empty());
    if let Some(message) = reported {
        return Err(QuotaError::unavailable(message));
    }
    if timed_out {
        return Err(QuotaError::unavailable("agy /usage timed out"));
    }
    if let Some(code) = exit.filter(|&code| code != 0) {
        let last = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(mask)
            .filter(|line| !line.is_empty());
        return Err(QuotaError::unavailable(mask(&match last {
            Some(line) => format!("agy exited with {code}: {line}"),
            None => format!("agy exited with {code}"),
        })));
    }
    Err(QuotaError::unavailable("agy reported no usage"))
}

/// The first structured error (`AGY_ERROR:{...}`) in `text` whose status or code is known.
fn agy_error(text: &str) -> Option<QuotaError> {
    text.lines()
        .filter_map(|line| line.split_once("AGY_ERROR:").map(|(_, rest)| rest.trim()))
        .filter(|rest| rest.starts_with('{'))
        .filter_map(|rest| {
            match serde_json::Deserializer::from_str(rest)
                .into_iter::<Value>()
                .next()
            {
                Some(Ok(Value::Object(object))) => Some(object),
                _ => None,
            }
        })
        .find_map(|error| {
            let status = error
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_uppercase);
            let code = error.get("error_code").and_then(Value::as_f64);
            let is =
                |name: &str, number: f64| status.as_deref() == Some(name) || code == Some(number);
            if is("UNAUTHENTICATED", 401.0) {
                Some(QuotaError::NotSignedIn)
            } else if is("PERMISSION_DENIED", 403.0) {
                Some(QuotaError::unavailable(
                    "no Antigravity quota for this account",
                ))
            } else if is("RESOURCE_EXHAUSTED", 429.0) {
                Some(QuotaError::unavailable("rate limited"))
            } else if code.is_some_and(|c| (500.0..600.0).contains(&c)) {
                Some(QuotaError::unavailable("Antigravity server error"))
            } else {
                None
            }
        })
}

/// The quota in the successful `usage` line of `stdout`: one group per group agy reports that
/// has a 5h or weekly window left, its windows 5h first.
fn parse_usage_output(stdout: &str) -> Result<Quota, QuotaError> {
    let unexpected = || QuotaError::unavailable(UNEXPECTED_OUTPUT);
    let envelope = usage_envelope(stdout).ok_or_else(unexpected)?;
    let groups = envelope
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(Value::as_object)
        .and_then(|data| data.get("groups"))
        .and_then(Value::as_array)
        .ok_or_else(unexpected)?;
    Ok(Quota {
        groups: groups.iter().filter_map(group).collect(),
    })
}

/// One of agy's groups; `None` when it is not one or has no window left.
fn group(value: &Value) -> Option<QuotaGroup> {
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())?;
    let buckets = value
        .get("buckets")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let kept: Vec<(&str, QuotaWindow)> = buckets.iter().filter_map(bucket).collect();
    let (first_id, _) = kept.first()?;
    let id = first_id
        .rsplit_once('-')
        .map_or(*first_id, |(prefix, _)| prefix)
        .to_string();
    let label = match id.as_str() {
        "gemini" => "Gemini".to_string(),
        "3p" => "Claude/GPT".to_string(),
        _ => name.to_string(),
    };
    let title = match value
        .get("description")
        .and_then(Value::as_str)
        .and_then(|d| d.split_once("Models within this group: "))
    {
        Some((_, models)) => format!("{name}: {models}"),
        None => name.to_string(),
    };
    let mut windows: Vec<QuotaWindow> = kept.into_iter().map(|(_, w)| w).collect();
    windows.sort_by_key(|w| w.id != "5h");
    Some(QuotaGroup {
        id,
        label: Some(label),
        title: Some(title),
        windows,
    })
}

/// One of agy's buckets as a window, with the bucket's id; `None` when it is disabled, not a
/// 5h or weekly one, or not complete.
fn bucket(value: &Value) -> Option<(&str, QuotaWindow)> {
    let b = value.as_object()?;
    if b.get("disabled") == Some(&Value::Bool(true)) {
        return None;
    }
    let id = b
        .get("id")
        .and_then(Value::as_str)
        .filter(|i| !i.is_empty())?;
    let remaining = b
        .get("remaining_fraction")
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())?;
    let window = match b.get("window").and_then(Value::as_str)? {
        "5h" => "5h",
        "weekly" => "7d",
        _ => return None,
    };
    let used_bp = ((1.0 - remaining) * 10000.0).round().max(0.0) as u64;
    let resets_at = b
        .get("reset_time")
        .and_then(Value::as_str)
        .and_then(rfc3339::parse)
        .filter(|&at| at >= EARLIEST_RESET);
    Some((
        id,
        QuotaWindow {
            id: window.to_string(),
            label: window.to_string(),
            used_bp,
            resets_at,
        },
    ))
}
