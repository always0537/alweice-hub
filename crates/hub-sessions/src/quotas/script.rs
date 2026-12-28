//! `HUB_TEST_QUOTA_SCRIPT` (test builds only): every quota read answered from a JSON file
//! instead of from the agent. The file is one object keyed by agent id:
//!
//! ```json
//! {
//!   "<agentId>": {"quota": {"groups": [...]}},
//!   "<agentId>": {"error": {"kind": "not_signed_in"}},
//!   "<agentId>": {"error": {"kind": "stale"}},
//!   "<agentId>": {"error": {"kind": "unavailable", "message": "rate limited", "retryAfter": 60},
//!                 "delayMs": 800}
//! }
//! ```
//!
//! `delayMs` (optional) is how long the read takes. The file is read again on every read; a
//! file that cannot be read, is not such an object, has no entry for the agent or an entry
//! that is not one of these answers `Unavailable` with [`NO_ENTRY`]. Only the read itself is
//! replaced: the agent's status and its reader's rules still apply.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_agent_base::quota::{Quota, QuotaError};
use serde::Deserialize;
use serde_json::Value;

use super::ReadOverride;

/// The message of a read the script has no answer for.
pub(crate) const NO_ENTRY: &str = "no quota script entry";

/// One agent's answer: an object with only `quota` or only `error`.
#[derive(Deserialize)]
enum Answer {
    #[serde(rename = "quota")]
    Quota(Quota),
    #[serde(rename = "error")]
    Error(ScriptError),
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ScriptError {
    NotSignedIn,
    Stale,
    #[serde(rename_all = "camelCase")]
    Unavailable {
        #[serde(default)]
        message: String,
        retry_after: Option<u64>,
    },
}

/// Reads through the script at `path`.
pub(crate) fn script_reader(path: PathBuf) -> ReadOverride {
    Arc::new(move |agent_id| {
        let path = path.clone();
        Box::pin(async move {
            let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
            let entry = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|mut file| file.get_mut(&agent_id).map(Value::take));
            let Some(mut entry) = entry else {
                return Err(QuotaError::unavailable(NO_ENTRY));
            };
            let delay = entry
                .as_object_mut()
                .and_then(|e| e.remove("delayMs"))
                .and_then(|d| d.as_u64());
            if let Some(ms) = delay {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            answer(entry)
        })
    })
}

/// The result an entry (without its `delayMs`) stands for.
fn answer(entry: Value) -> Result<Quota, QuotaError> {
    match serde_json::from_value::<Answer>(entry) {
        Ok(Answer::Quota(quota)) => Ok(quota),
        Ok(Answer::Error(ScriptError::NotSignedIn)) => Err(QuotaError::NotSignedIn),
        Ok(Answer::Error(ScriptError::Stale)) => Err(QuotaError::Stale),
        Ok(Answer::Error(ScriptError::Unavailable {
            message,
            retry_after,
        })) => Err(QuotaError::Unavailable {
            message,
            retry_after,
        }),
        Err(_) => Err(QuotaError::unavailable(NO_ENTRY)),
    }
}
