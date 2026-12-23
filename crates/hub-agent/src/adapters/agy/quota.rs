//! agy's quota, read by running `agy -p /usage --output-format json` and sorting out what it
//! printed.
//!
//! It runs in an empty folder of its own: agy treats the folder it starts in as a workspace,
//! and the quota must not depend on (or read) whatever folder the core happens to be in.
//! agy leaves helper processes behind, so the whole process group is killed once the run is
//! over, however it ended (also when the future is dropped half way).
//!
//! The order of the checks in [`judge_run`] is a product rule: a usage line beats any error
//! text, and a structured error beats the signed-out phrases.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt};

use super::{Agy, token_files};
use crate::quota::{BoxFuture, Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow, mask};
use crate::{AgentEnv, AgentKind, cli_not_found_hint};

#[cfg(test)]
mod tests;

pub(super) static AGY_QUOTA: AgyQuota = AgyQuota;

pub(super) struct AgyQuota;

const USAGE_ARGS: [&str; 6] = [
    "-p",
    "/usage",
    "--output-format",
    "json",
    "--print-timeout",
    "20s",
];

/// The whole run, including agy's own `--print-timeout`.
const RUN_LIMIT: Duration = Duration::from_secs(30);

/// Bytes kept of stdout and of stderr each; the rest is read and thrown away, so agy never
/// blocks on a full pipe.
const KEEP_BYTES: usize = 512 * 1024;

/// Reset times before this (1971-01-01) are agy's way of saying there is none.
const EARLIEST_RESET: i64 = 31_536_000;

/// What agy prints to stderr when it wants a browser sign-in (matched case and all).
const SIGN_IN_PROMPT: &str = "Authentication required. Please visit the URL";

/// What agy prints when it is not signed in, matched against lowercased output.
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

const ERROR_MARK: &str = "AGY_ERROR:";

const TITLE_MODELS: &str = "Models within this group: ";

impl QuotaReader for AgyQuota {
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        _dir: Option<&'a Path>,
        probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>> {
        Box::pin(run_probe(env, probe_dir, RUN_LIMIT))
    }

    fn needs_cli(&self) -> bool {
        true
    }

    fn reads_after_turn(&self) -> bool {
        true
    }

    fn sign_in_file(&self, home: &Path) -> Option<std::path::PathBuf> {
        token_files(home)
            .into_iter()
            .filter_map(|file| {
                let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
                Some((changed, file))
            })
            .max_by_key(|(changed, _)| *changed)
            .map(|(_, file)| file)
    }
}

fn fail(text: &str) -> QuotaError {
    QuotaError::unavailable(mask(text))
}

/// Kills the group when dropped: on Linux dropping a `ProcessGroup` leaves the processes
/// running, and this also covers the future being dropped before the run is over.
struct KillOnDrop(hub_platform::ProcessGroup);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill();
    }
}

/// Runs `agy -p /usage` once in `probe`, giving up after `limit`.
async fn run_probe(env: &AgentEnv, probe: &Path, limit: Duration) -> Result<Quota, QuotaError> {
    // Looked up before the folder is made: no agy, nothing left on disk.
    let Some(agy) = env.find_cli(&Agy) else {
        return Err(fail(&cli_not_found_hint(Agy.executable())));
    };
    if let Err(e) = std::fs::create_dir_all(probe) {
        return Err(fail(&format!("couldn't make {}: {e}", probe.display())));
    }

    let mut cmd = tokio::process::Command::new(&agy);
    cmd.args(USAGE_ARGS)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .current_dir(probe)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let couldnt_run = |e: std::io::Error| fail(&format!("couldn't run agy: {e}"));
    let (mut child, group) = hub_platform::spawn_grouped(cmd).map_err(couldnt_run)?;
    let group = KillOnDrop(group);

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    // The buffers live out here so that what was read before a timeout is still there after
    // the reading future is dropped.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let finished = tokio::time::timeout(limit, async {
        let (status, (), ()) = tokio::join!(
            child.wait(),
            drain_optional(stdout_pipe, &mut stdout),
            drain_optional(stderr_pipe, &mut stderr),
        );
        status
    })
    .await;
    drop(group);

    let (exit_code, timed_out) = match finished {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(couldnt_run(e)),
        Err(_) => (None, true),
    };
    judge_run(
        &String::from_utf8_lossy(&stdout),
        &String::from_utf8_lossy(&stderr),
        exit_code,
        timed_out,
    )
}

async fn drain_optional(pipe: Option<impl AsyncRead + Unpin>, kept: &mut Vec<u8>) {
    if let Some(pipe) = pipe {
        drain_capped(pipe, kept).await;
    }
}

/// Reads `reader` to its end, appending to `kept` until it holds [`KEEP_BYTES`].
async fn drain_capped(mut reader: impl AsyncRead + Unpin, kept: &mut Vec<u8>) {
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let room = KEEP_BYTES.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
    }
}

/// The objects among stdout's lines; any other line is noise agy or its updater printed.
fn json_lines(stdout: &str) -> Vec<Map<String, Value>> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .filter_map(|line| match serde_json::from_str(line) {
            Ok(Value::Object(object)) => Some(object),
            _ => None,
        })
        .collect()
}

/// What a finished (or timed out) run of `agy -p /usage` means.
fn judge_run(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
) -> Result<Quota, QuotaError> {
    let lines = json_lines(stdout);

    // `/usage` should never reach the model; if it did, its output is not a quota.
    if lines.iter().any(ran_a_turn) {
        return Err(fail("usage ran a model turn"));
    }
    if let Some(usage) = lines.iter().find(|line| is_usage_line(line)) {
        return usage_to_quota(usage);
    }
    if let Some(error) = first_known_agy_error(stdout, stderr) {
        return Err(error);
    }
    if stderr.contains(SIGN_IN_PROMPT) || says_signed_out(stdout) || says_signed_out(stderr) {
        return Err(QuotaError::NotSignedIn);
    }
    if let Some(message) = lines
        .iter()
        .filter(|line| line.get("status").and_then(Value::as_str) == Some("ERROR"))
        .filter_map(|line| line.get("error").and_then(Value::as_str))
        .map(mask)
        .find(|message| !message.is_empty())
    {
        return Err(QuotaError::unavailable(message));
    }
    if timed_out {
        return Err(fail("agy /usage timed out"));
    }
    match exit_code {
        Some(code) if code != 0 => {
            let last = stderr
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map(mask)
                .unwrap_or_default();
            if last.is_empty() {
                Err(fail(&format!("agy exited with {code}")))
            } else {
                Err(fail(&format!("agy exited with {code}: {last}")))
            }
        }
        _ => Err(fail("agy reported no usage")),
    }
}

fn ran_a_turn(line: &Map<String, Value>) -> bool {
    let turns = line
        .get("num_turns")
        .and_then(Value::as_f64)
        .is_some_and(|n| n > 0.0);
    let conversation = line
        .get("conversation_id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    let denied = line
        .get("denied_actions")
        .and_then(Value::as_array)
        .is_some_and(|actions| !actions.is_empty());
    turns || conversation || denied
}

fn is_usage_line(line: &Map<String, Value>) -> bool {
    line.get("status").and_then(Value::as_str) == Some("SUCCESS")
        && line
            .get("command")
            .and_then(|command| command.get("name"))
            .and_then(Value::as_str)
            == Some("usage")
}

fn says_signed_out(text: &str) -> bool {
    let lower = text.to_lowercase();
    SIGNED_OUT_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
}

/// The first `AGY_ERROR:{...}` in stdout then stderr that maps to a known error.
fn first_known_agy_error(stdout: &str, stderr: &str) -> Option<QuotaError> {
    stdout
        .lines()
        .chain(stderr.lines())
        .filter_map(agy_error_object)
        .find_map(|object| known_agy_error(&object))
}

/// The JSON object after `AGY_ERROR:` on `line`. Only the first JSON value is read, so text
/// after the object does not spoil it.
fn agy_error_object(line: &str) -> Option<Map<String, Value>> {
    let (_, rest) = line.split_once(ERROR_MARK)?;
    let rest = rest.trim_start();
    if !rest.starts_with('{') {
        return None;
    }
    match serde_json::Deserializer::from_str(rest)
        .into_iter::<Value>()
        .next()?
    {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

/// Status and code are checked group by group in this order, so when they disagree the
/// earlier group wins.
fn known_agy_error(object: &Map<String, Value>) -> Option<QuotaError> {
    let status = object.get("status").and_then(Value::as_str);
    // Only a JSON number counts: `"401"` is not a code.
    let code = object.get("error_code").and_then(Value::as_f64);
    let is = |name: &str, number: f64| {
        status.is_some_and(|s| s.eq_ignore_ascii_case(name)) || code == Some(number)
    };
    if is("UNAUTHENTICATED", 401.0) {
        Some(QuotaError::NotSignedIn)
    } else if is("PERMISSION_DENIED", 403.0) {
        Some(fail("no Antigravity quota for this account"))
    } else if is("RESOURCE_EXHAUSTED", 429.0) {
        Some(fail("rate limited"))
    } else if code.is_some_and(|c| (500.0..=599.0).contains(&c)) {
        Some(fail("Antigravity server error"))
    } else {
        None
    }
}

/// The quota of the first usage line in `stdout`, with none of the other checks.
#[cfg(test)]
fn parse_usage(stdout: &str) -> Result<Quota, QuotaError> {
    json_lines(stdout)
        .iter()
        .find(|line| is_usage_line(line))
        .map_or_else(|| Err(fail("agy reported no usage")), usage_to_quota)
}

/// The quota a usage line holds. Only `command.data` not being an object or `groups` not being
/// an array make it unreadable; anything wrong further in drops just that group or bucket.
fn usage_to_quota(usage: &Map<String, Value>) -> Result<Quota, QuotaError> {
    let groups = usage
        .get("command")
        .and_then(|command| command.get("data"))
        .and_then(Value::as_object)
        .and_then(|data| data.get("groups"))
        .and_then(Value::as_array)
        .ok_or_else(|| fail("unexpected usage output"))?;
    Ok(Quota {
        groups: groups
            .iter()
            .filter_map(Value::as_object)
            .filter_map(to_group)
            .collect(),
    })
}

fn non_empty_str<'v>(object: &'v Map<String, Value>, key: &str) -> Option<&'v str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn to_group(group: &Map<String, Value>) -> Option<QuotaGroup> {
    let name = non_empty_str(group, "name")?;
    let mut windows: Vec<(&str, QuotaWindow)> = group
        .get("buckets")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_object)
        .filter_map(to_window)
        .collect();
    let (first_id, _) = windows.first()?;
    let id = first_id
        .rsplit_once('-')
        .map_or(*first_id, |(head, _)| head)
        .to_string();
    // agy prints weekly before 5h; the toolbar always shows the short window first.
    windows.sort_by_key(|(_, window)| window.id != "5h");
    let label = match id.as_str() {
        "gemini" => "Gemini".to_string(),
        "3p" => "Claude/GPT".to_string(),
        _ => name.to_string(),
    };
    let models = group
        .get("description")
        .and_then(Value::as_str)
        .and_then(|description| description.split_once(TITLE_MODELS))
        .map(|(_, models)| models);
    let title = match models {
        Some(models) => format!("{name}: {models}"),
        None => name.to_string(),
    };
    Some(QuotaGroup {
        id,
        label: Some(label),
        title: Some(title),
        windows: windows.into_iter().map(|(_, window)| window).collect(),
    })
}

/// A bucket as a window, with the bucket's id; `None` for a bucket that is to be left out.
fn to_window(bucket: &Map<String, Value>) -> Option<(&str, QuotaWindow)> {
    if bucket.get("disabled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = non_empty_str(bucket, "id")?;
    let window = match bucket.get("window").and_then(Value::as_str)? {
        "5h" => "5h",
        "weekly" => "7d",
        _ => return None,
    };
    let remaining = bucket
        .get("remaining_fraction")
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())?;
    let used_bp = ((1.0 - remaining) * 10_000.0).round().max(0.0) as u64;
    let resets_at = bucket
        .get("reset_time")
        .and_then(Value::as_str)
        .and_then(crate::adapters::rfc3339::parse)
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
