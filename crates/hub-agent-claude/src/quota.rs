//! Claude's account quota, read once from Anthropic's OAuth usage endpoint with the access
//! token in the account folder's `.credentials.json`.
//!
//! The Hub's own rule (ADR-17-1, DESIGN-17 I2); claude-agent-sdk has no usage endpoint. The
//! credentials file is only read: the token is never refreshed or written back (refreshing
//! rotates the refresh token and could sign the user's Claude Code out). An expired token is
//! [`QuotaError::Stale`]: Claude Code renews it the next time it uses the account.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hub_agent_base::adapters::rfc3339;
use hub_agent_base::quota::{
    BoxFuture, ExtraUsage, MAIN_GROUP, MODEL_WINDOW, Quota, QuotaError, QuotaGroup, QuotaReader,
    QuotaWindow, mask,
};
use hub_agent_base::{AgentEnv, dir_path};
use serde_json::{Map, Value};

use super::{CREDENTIALS_FILE, Claude};

#[cfg(test)]
mod tests;

pub(super) struct ClaudeQuota;

pub(super) static CLAUDE_QUOTA: ClaudeQuota = ClaudeQuota;

/// The only address the quota is read from; nothing changes it.
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const BETA: &str = "oauth-2025-04-20";
const USER_AGENT: &str = concat!("alweice-hub/", env!("CARGO_PKG_VERSION"));

const CREDENTIALS_UNREADABLE: &str = "credentials unreadable";
const UNEXPECTED_RESPONSE: &str = "unexpected usage response";

impl QuotaReader for ClaudeQuota {
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        dir: Option<&'a Path>,
        _probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>> {
        let account_dir = dir_path(&Claude, &env.home, dir);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                read_with(
                    &account_dir,
                    now_ms(),
                    USAGE_URL,
                    CONNECT_TIMEOUT,
                    TOTAL_TIMEOUT,
                )
            })
            .await
            .unwrap_or_else(|e| Err(QuotaError::unavailable(mask(&e.to_string()))))
        })
    }

    fn needs_cli(&self) -> bool {
        false
    }

    fn reads_after_turn(&self) -> bool {
        false
    }

    fn sign_in_file(&self, _home: &Path) -> Option<std::path::PathBuf> {
        None
    }
}

/// Milliseconds since the Unix epoch, the unit of `expiresAt`.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Reads the credentials in `account_dir`, asks `url` and turns the answer into a [`Quota`].
/// `now_ms` decides whether the token has expired.
fn read_with(
    account_dir: &Path,
    now_ms: i64,
    url: &str,
    connect: Duration,
    total: Duration,
) -> Result<Quota, QuotaError> {
    let token = credentials(account_dir, now_ms)?;
    match fetch(url, &token, connect, total) {
        Ok((status, retry_after, body)) => classify(status, retry_after, &body),
        Err(e) => {
            let message = mask(&e);
            Err(QuotaError::unavailable(if message.is_empty() {
                "network error".to_string()
            } else {
                message
            }))
        }
    }
}

/// The access token in `<account_dir>/.credentials.json`. No file: [`QuotaError::Stale`] (the
/// account may keep its sign-in elsewhere; the turns bring the quota then). A file that cannot
/// be read or has no token (Claude Code may be halfway through rewriting it): unavailable, not
/// signed out. An `expiresAt` before `now_ms`: [`QuotaError::Stale`].
fn credentials(account_dir: &Path, now_ms: i64) -> Result<String, QuotaError> {
    let bytes = match fs::read(account_dir.join(CREDENTIALS_FILE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(QuotaError::Stale),
        Err(_) => return Err(QuotaError::unavailable(CREDENTIALS_UNREADABLE)),
    };
    let unreadable = || QuotaError::unavailable(CREDENTIALS_UNREADABLE);
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
    let oauth = value
        .as_object()
        .and_then(|o| o.get("claudeAiOauth"))
        .ok_or_else(unreadable)?;
    let token = oauth
        .get("accessToken")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(unreadable)?;
    let expires_at = oauth
        .get("expiresAt")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));
    if expires_at.is_some_and(|at| at < now_ms) {
        return Err(QuotaError::Stale);
    }
    Ok(token.to_string())
}

/// Asks `url` once with `token`. `Ok` holds the status, the `Retry-After` seconds and the body,
/// whatever the status; `Err` is text for the network-error path and never holds the token.
fn fetch(
    url: &str,
    token: &str,
    connect: Duration,
    total: Duration,
) -> Result<(u16, Option<u64>, String), String> {
    let agent = hub_http::agent(url, connect, total)?;
    // ureq turns 4xx and 5xx into errors by default, which would hide the 403 body and the
    // 429 `Retry-After` that `classify` needs.
    let mut response = agent
        .get(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("anthropic-beta", BETA)
        .header("User-Agent", USER_AGENT)
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get("Retry-After")
        .and_then(|v| v.to_str().ok())
        .and_then(retry_after_seconds);
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    Ok((status, retry_after, body))
}

/// A `Retry-After` value as whole seconds; the HTTP-date form is not used.
fn retry_after_seconds(value: &str) -> Option<u64> {
    value.trim().parse().ok()
}

/// What a usage endpoint answer with `status` means for the quota.
fn classify(status: u16, retry_after: Option<u64>, body: &str) -> Result<Quota, QuotaError> {
    match status {
        200 => parse_usage(body),
        // A 403 is a missing scope only when the body says so; any other 403 means the token
        // is no good, like a 401.
        403 if body.contains("user:profile") => Err(QuotaError::unavailable(
            "token lacks the user:profile scope",
        )),
        401 | 403 => Err(QuotaError::NotSignedIn),
        429 => Err(QuotaError::Unavailable {
            message: "rate limited".to_string(),
            retry_after,
        }),
        other => Err(QuotaError::unavailable(format!("HTTP {other}"))),
    }
}

/// The windows of a usage response: one group, [`MAIN_GROUP`], with 5h (`five_hour`), 7d
/// (`seven_day`) and each model's weekly window (`limits[]` entries of kind `weekly_scoped`
/// with a model name), those it has, in that order. No window at all: no group. Fields it does
/// not use are ignored; a used field of the wrong shape makes the whole response unexpected.
fn parse_usage(body: &str) -> Result<Quota, QuotaError> {
    let unexpected = || QuotaError::unavailable(UNEXPECTED_RESPONSE);
    let value: Value = serde_json::from_str(body).map_err(|_| unexpected())?;
    let usage = value.as_object().ok_or_else(unexpected)?;
    let mut windows = Vec::new();
    for (key, id) in [("five_hour", "5h"), ("seven_day", "7d")] {
        match usage.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::Object(limit)) => {
                let used =
                    share(limit, "utilization_precise", "utilization").ok_or_else(unexpected)?;
                let resets_at = resets_at(limit).ok_or_else(unexpected)?;
                windows.push(window(id.to_string(), id.to_string(), used, resets_at));
            }
            Some(_) => return Err(unexpected()),
        }
    }
    match usage.get("limits") {
        None | Some(Value::Null) => {}
        Some(Value::Array(limits)) => {
            for limit in limits {
                let Some(limit) = limit.as_object() else {
                    continue;
                };
                if limit.get("kind").and_then(Value::as_str) != Some("weekly_scoped") {
                    continue;
                }
                let Some(name) = limit
                    .get("scope")
                    .and_then(|s| s.get("model"))
                    .and_then(|m| m.get("display_name"))
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                else {
                    continue;
                };
                let used = share(limit, "percent_precise", "percent").ok_or_else(unexpected)?;
                let resets_at = resets_at(limit).ok_or_else(unexpected)?;
                windows.push(window(
                    format!("{MODEL_WINDOW}{name}"),
                    name.to_string(),
                    used,
                    resets_at,
                ));
            }
        }
        Some(_) => return Err(unexpected()),
    }
    let extra = extra_usage(usage);
    if windows.is_empty() {
        return Ok(Quota {
            groups: Vec::new(),
            extra,
        });
    }
    Ok(Quota {
        extra,
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows,
        }],
    })
}

/// `extra_usage` of a usage response (PRD-58): there to be used when it `is_enabled` and its own
/// limit is not reached. `None` when it is missing or says nothing of that.
fn extra_usage(usage: &Map<String, Value>) -> Option<ExtraUsage> {
    let extra = usage.get("extra_usage")?.as_object()?;
    let flag = |name: &str| extra.get(name).and_then(Value::as_bool);
    Some(ExtraUsage {
        available: flag("is_enabled")? && flag("spend_limit_reached") != Some(true),
        spending_until: None,
    })
}

/// The percentage used: `precise` when it is there, else `plain`. `None` when the one used is
/// not a finite number of at least 0 (a `precise` that is there but not a number included).
fn share(limit: &Map<String, Value>, precise: &str, plain: &str) -> Option<f64> {
    let x = match limit.get(precise) {
        None | Some(Value::Null) => limit.get(plain)?.as_f64()?,
        Some(value) => value.as_f64()?,
    };
    (x.is_finite() && x >= 0.0).then_some(x)
}

/// `resets_at` in unix seconds: `Some(None)` when missing or `null`, `None` when it is not an
/// RFC 3339 time.
fn resets_at(limit: &Map<String, Value>) -> Option<Option<i64>> {
    match limit.get("resets_at") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => rfc3339::parse(s).map(Some),
        Some(_) => None,
    }
}

/// A window `percent` % used (rounded to whole basis points).
fn window(id: String, label: String, percent: f64, resets_at: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        id,
        label,
        used_bp: (percent * 100.0).round() as u64,
        resets_at,
    }
}
