//! The types of an account's quota, shared by every kind of agent (DESIGN-17).
//!
//! A share of a quota is always an integer in basis points: 1 bp = 0.01 %, 10000 = 100 %. An
//! integer keeps [`crate::session::SessionEvent`] `Eq` and leaves no floating-point error to
//! round the wrong way; a fraction is turned into basis points once, rounded to the nearest.
//!
//! Each kind reads its quota through its [`QuotaReader`] ([`crate::AgentKind::quota`]); errors
//! carry text passed through [`mask`].

use std::path::{Path, PathBuf};

pub use hub_mask::{MESSAGE_CHARS, mask};
use serde::{Deserialize, Serialize};

use crate::AgentEnv;

#[cfg(test)]
mod tests;

/// One quota window of an account: how much of it is used, in basis points (1 bp = 0.01 %,
/// 10000 = 100 %, more than 10000 when over the limit), and when it resets (unix seconds,
/// `None` when unknown). JSON: `{"id":"5h","label":"5h","usedBp":1500,"resetsAt":1796979600}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_bp: u64,
    pub resets_at: Option<i64>,
}

/// An account's quota as read once: its groups of windows, in the order they are shown. Empty
/// when the account reported no window at all. JSON (camelCase):
/// `{"groups":[{"id":"main","label":null,"title":null,"windows":[...]}]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub groups: Vec<QuotaGroup>,
    /// `None` when the agent does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<ExtraUsage>,
}

/// What an account may use beyond its plan, which costs money (PRD-58). JSON:
/// `{"available":true,"spendingUntil":null}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraUsage {
    /// Work goes on, at a cost, once a window is full.
    pub available: bool,
    /// It is being used now: when the plan can be used again (unix seconds).
    #[serde(default)]
    pub spending_until: Option<i64>,
}

/// Windows that share a limit (for example a family of models). `label` is the short name shown
/// next to the windows, `title` the longer one shown on hover; both are `null` in JSON when the
/// kind has a single group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaGroup {
    pub id: String,
    pub label: Option<String>,
    pub title: Option<String>,
    pub windows: Vec<QuotaWindow>,
}

/// The id of the one group of a kind whose turns bring their own windows; the windows of a
/// turn are merged into this group.
pub const MAIN_GROUP: &str = "main";

/// How the id of a window that limits only one model begins, in [`MAIN_GROUP`].
pub const MODEL_WINDOW: &str = "model:";

/// Why reading a quota gave no [`Quota`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaError {
    /// The account is not signed in (or its sign-in was refused).
    NotSignedIn,
    /// Not readable now, but no error either: the quota comes again later on its own (for
    /// example once the CLI has renewed an expired sign-in).
    Stale,
    /// Reading failed. `message` is one line, already passed through [`mask`], at most
    /// [`MESSAGE_CHARS`] characters. `retry_after` is how many seconds the service asked to
    /// wait before the next read, when it said.
    Unavailable {
        message: String,
        retry_after: Option<u64>,
    },
}

impl QuotaError {
    /// [`QuotaError::Unavailable`] with `message` (already masked) and no `retry_after`.
    pub fn unavailable(message: impl Into<String>) -> QuotaError {
        QuotaError::Unavailable {
            message: message.into(),
            retry_after: None,
        }
    }
}

/// A boxed future that can be sent between threads.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// How one kind of agent reads an account's quota ([`crate::AgentKind::quota`]).
pub trait QuotaReader: Send + Sync {
    /// Reads the account's quota once. `dir` is the agent's folder (`None`: the kind's
    /// default); `probe_dir` is an empty folder a CLI may run in (made when missing).
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        dir: Option<&'a Path>,
        probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>>;
    /// Whether reading runs the kind's CLI (so a CLI not on PATH means no reading).
    fn needs_cli(&self) -> bool;
    /// Whether a turn brings no quota of its own, so the quota is read after each turn.
    fn reads_after_turn(&self) -> bool;
    /// The file whose change means the account was signed in again; `None` when a
    /// `NotSignedIn` does not stop the reading, also because there is no file to wait for now.
    fn sign_in_file(&self, home: &Path) -> Option<PathBuf>;
}
