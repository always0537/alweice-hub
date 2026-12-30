//! claude-agent-sdk has no usage endpoint. The token is never refreshed here: that rotates the
//! refresh token and could sign the user's Claude Code out. Claude Code renews an expired one
//! itself.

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

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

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

/// Without a file the account may keep its sign-in elsewhere; one without a token may be halfway
/// through being rewritten by Claude Code.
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

/// The text of an `Err` must never hold the token.
fn fetch(
    url: &str,
    token: &str,
    connect: Duration,
    total: Duration,
) -> Result<(u16, Option<u64>, String), String> {
    let agent = hub_http::agent(url, connect, total)?;
    // ureq turns 4xx and 5xx into errors by default, which would hide the body and `Retry-After`.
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

fn retry_after_seconds(value: &str) -> Option<u64> {
    value.trim().parse().ok()
}

fn classify(status: u16, retry_after: Option<u64>, body: &str) -> Result<Quota, QuotaError> {
    match status {
        200 => parse_usage(body),
        // A 403 is a missing scope only when the body says so; any other means the token is no
        // good.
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

fn extra_usage(usage: &Map<String, Value>) -> Option<ExtraUsage> {
    let extra = usage.get("extra_usage")?.as_object()?;
    let flag = |name: &str| extra.get(name).and_then(Value::as_bool);
    Some(ExtraUsage {
        available: flag("is_enabled")? && flag("spend_limit_reached") != Some(true),
        spending_until: None,
    })
}

fn share(limit: &Map<String, Value>, precise: &str, plain: &str) -> Option<f64> {
    let x = match limit.get(precise) {
        None | Some(Value::Null) => limit.get(plain)?.as_f64()?,
        Some(value) => value.as_f64()?,
    };
    (x.is_finite() && x >= 0.0).then_some(x)
}

fn resets_at(limit: &Map<String, Value>) -> Option<Option<i64>> {
    match limit.get("resets_at") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => rfc3339::parse(s).map(Some),
        Some(_) => None,
    }
}

fn window(id: String, label: String, percent: f64, resets_at: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        id,
        label,
        used_bp: (percent * 100.0).round() as u64,
        resets_at,
    }
}
