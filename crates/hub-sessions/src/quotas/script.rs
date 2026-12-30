use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_agent_base::quota::{Quota, QuotaError};
use serde::Deserialize;
use serde_json::Value;

use super::ReadOverride;

pub(crate) const NO_ENTRY: &str = "no quota script entry";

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
