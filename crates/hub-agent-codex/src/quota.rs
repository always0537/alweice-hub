//! Codex 0.149.1 answers "authentication required" both when signed out and when signed in
//! with an API key, which has no plan limits; `account/read` tells them apart.

use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_agent_base::AgentEnv;
use hub_agent_base::quota::{
    BoxFuture, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaReader, mask,
};
use hub_agent_base::session::{AgentCtx, DriverError};
use serde_json::{Value, json};

use super::limits;
use super::server::ShortLived;

#[cfg(test)]
mod tests;

pub(super) struct CodexQuota;

pub(super) static CODEX_QUOTA: CodexQuota = CodexQuota;

const READ_LIMIT: Duration = Duration::from_secs(30);

const METHOD: &str = "account/rateLimits/read";

const SIGN_IN_WORDS: [&str; 3] = ["auth", "login", "401"];

impl QuotaReader for CodexQuota {
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        dir: Option<&'a Path>,
        probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>> {
        Box::pin(read_with(env, dir, probe_dir, READ_LIMIT))
    }

    fn needs_cli(&self) -> bool {
        true
    }

    /// A turn brings its own rate limits.
    fn reads_after_turn(&self) -> bool {
        false
    }

    fn sign_in_file(&self, _home: &Path) -> Option<PathBuf> {
        None
    }
}

async fn read_with(
    env: &AgentEnv,
    dir: Option<&Path>,
    probe_dir: &Path,
    limit: Duration,
) -> Result<Quota, QuotaError> {
    if let Err(e) = std::fs::create_dir_all(probe_dir) {
        return Err(QuotaError::unavailable(mask(&format!(
            "couldn't make {}: {e}",
            probe_dir.display()
        ))));
    }
    let ctx = AgentCtx { env, dir };
    tokio::time::timeout(limit, read_once(ctx, probe_dir))
        .await
        .unwrap_or_else(|_| Err(QuotaError::unavailable("timed out")))
}

async fn read_once(ctx: AgentCtx<'_>, probe_dir: &Path) -> Result<Quota, QuotaError> {
    let mut server = ShortLived::start_in(ctx, probe_dir)
        .await
        .map_err(to_quota_error)?;
    // The protocol's params for this method are `null`; Codex 0.149.1 takes it.
    let result = match server.call(METHOD, Value::Null).await {
        Err(DriverError::Rejected(message)) if mentions_sign_in(&message) => {
            Err(sign_in_error(&mut server, &message).await)
        }
        result => result.map_err(to_quota_error),
    };
    server.end().await;
    to_quota(&result?)
}

fn to_quota(result: &Value) -> Result<Quota, QuotaError> {
    let windows = limits::windows(result);
    if windows.is_empty() {
        return Err(QuotaError::unavailable("no rate limits reported"));
    }
    Ok(Quota {
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows,
        }],
        extra: limits::extra(result),
    })
}

fn mentions_sign_in(message: &str) -> bool {
    let lower = message.to_lowercase();
    SIGN_IN_WORDS.iter().any(|word| lower.contains(word))
}

async fn sign_in_error(server: &mut ShortLived, message: &str) -> QuotaError {
    let account = server
        .call("account/read", json!({ "refreshToken": false }))
        .await;
    match account {
        Ok(result) if result.get("account").is_some_and(Value::is_null) => QuotaError::NotSignedIn,
        _ => QuotaError::unavailable(mask(message)),
    }
}

fn to_quota_error(error: DriverError) -> QuotaError {
    match error {
        DriverError::Rejected(message) => QuotaError::unavailable(mask(&message)),
        other => QuotaError::unavailable(mask(&other.to_string())),
    }
}
