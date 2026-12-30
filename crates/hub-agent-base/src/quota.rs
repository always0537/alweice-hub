use std::path::{Path, PathBuf};

pub use hub_mask::{MESSAGE_CHARS, mask};
use serde::{Deserialize, Serialize};

use crate::AgentEnv;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_bp: u64,
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub groups: Vec<QuotaGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<ExtraUsage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraUsage {
    pub available: bool,
    #[serde(default)]
    pub spending_until: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaGroup {
    pub id: String,
    pub label: Option<String>,
    pub title: Option<String>,
    pub windows: Vec<QuotaWindow>,
}

pub const MAIN_GROUP: &str = "main";

pub const MODEL_WINDOW: &str = "model:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaError {
    NotSignedIn,
    Stale,
    Unavailable {
        message: String,
        retry_after: Option<u64>,
    },
}

impl QuotaError {
    pub fn unavailable(message: impl Into<String>) -> QuotaError {
        QuotaError::Unavailable {
            message: message.into(),
            retry_after: None,
        }
    }
}

pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

pub trait QuotaReader: Send + Sync {
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        dir: Option<&'a Path>,
        probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>>;
    fn needs_cli(&self) -> bool;
    fn reads_after_turn(&self) -> bool;
    fn sign_in_file(&self, home: &Path) -> Option<PathBuf>;
}
