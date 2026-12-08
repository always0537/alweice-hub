//! A session driver that answers from a script file, for tests. It is in no adapter, so only
//! a test (or a test build that turns on the `fake` feature) can reach it.
//!
//! The script is JSON, read again on every call, so a test can change the answers by
//! rewriting the file:
//!
//! ```json
//! {
//!   "existing": [{"agentSessionId": "8f1c...", "title": "Refactor main", "updatedAt": 1765180800}],
//!   "listError": null,
//!   "listHang": false,
//!   "history": {
//!     "8f1c...0001": {"items": [{"type": "user", "text": "hi"}], "title": "Refactor main", "updatedAt": 1765181000},
//!     "8f1c...0002": {"error": {"kind": "history_missing"}},
//!     "8f1c...0003": {"hang": true}
//!   }
//! }
//! ```
//!
//! Missing keys are empty (`[]`, `null`, `false`, `{}`). An error is `{"kind", "message"}`, `kind`
//! one of `history_missing`, `cli_not_found`, `spawn`, `protocol`, `rejected`, `exited` (the
//! [`DriverError`] of that name; `message` is its text, where it has one). A hang never
//! answers. A script that cannot be read or is not of this shape is
//! `DriverError::Protocol("script: <why>")`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Deserialize;

use super::{AgentCtx, DriverError, ExistingSession, Item, SessionDriver, Transcript};

#[cfg(test)]
mod tests;

/// A call made to a [`ScriptDriver`], with what it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptCall {
    History {
        agent_session_id: String,
        cwd: PathBuf,
        dir: Option<PathBuf>,
    },
    ListExisting {
        cwd: PathBuf,
        dir: Option<PathBuf>,
    },
}

/// Answers from the script file at its path, and records every call. See the module
/// documentation.
#[derive(Debug)]
pub struct ScriptDriver {
    script: PathBuf,
    calls: Mutex<Vec<ScriptCall>>,
}

impl ScriptDriver {
    pub fn new(script: PathBuf) -> ScriptDriver {
        ScriptDriver {
            script,
            calls: Mutex::new(Vec::new()),
        }
    }

    /// The calls made so far, in order.
    pub fn calls(&self) -> Vec<ScriptCall> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn record(&self, call: ScriptCall) {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(call);
    }

    fn read(&self) -> Result<Script, DriverError> {
        let bytes = std::fs::read(&self.script).map_err(|e| script_error(&e))?;
        serde_json::from_slice(&bytes).map_err(|e| script_error(&e))
    }
}

fn script_error(why: &dyn std::fmt::Display) -> DriverError {
    DriverError::Protocol(format!("script: {why}"))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Script {
    existing: Vec<ExistingSession>,
    list_error: Option<ScriptError>,
    list_hang: bool,
    history: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct ScriptError {
    kind: String,
    #[serde(default)]
    message: String,
}

impl ScriptError {
    fn to_driver_error(&self) -> DriverError {
        let message = self.message.clone();
        match self.kind.as_str() {
            "history_missing" => DriverError::HistoryMissing,
            "cli_not_found" => DriverError::CliNotFound,
            "spawn" => DriverError::Spawn(message),
            "protocol" => DriverError::Protocol(message),
            "rejected" => DriverError::Rejected(message),
            "exited" => DriverError::Exited,
            other => script_error(&format!("unknown error kind {other:?}")),
        }
    }
}

/// One entry of `history`.
enum HistoryEntry {
    Hang,
    Error(ScriptError),
    Found(Transcript),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordedHistory {
    items: Vec<Item>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    updated_at: Option<i64>,
}

fn history_entry(value: serde_json::Value) -> Result<HistoryEntry, DriverError> {
    if value.get("hang").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(HistoryEntry::Hang);
    }
    if let Some(error) = value.get("error") {
        let error = ScriptError::deserialize(error).map_err(|e| script_error(&e))?;
        return Ok(HistoryEntry::Error(error));
    }
    let recorded = RecordedHistory::deserialize(value).map_err(|e| script_error(&e))?;
    Ok(HistoryEntry::Found(Transcript {
        items: recorded.items,
        title: recorded.title,
        updated_at: recorded.updated_at,
    }))
}

#[async_trait::async_trait]
impl SessionDriver for ScriptDriver {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        self.record(ScriptCall::History {
            agent_session_id: agent_session_id.to_string(),
            cwd: cwd.to_path_buf(),
            dir: ctx.dir.map(Path::to_path_buf),
        });
        let mut script = self.read()?;
        let Some(value) = script.history.remove(agent_session_id) else {
            return Err(DriverError::HistoryMissing);
        };
        match history_entry(value)? {
            HistoryEntry::Hang => std::future::pending().await,
            HistoryEntry::Error(error) => Err(error.to_driver_error()),
            HistoryEntry::Found(transcript) => Ok(transcript),
        }
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        self.record(ScriptCall::ListExisting {
            cwd: cwd.to_path_buf(),
            dir: ctx.dir.map(Path::to_path_buf),
        });
        let script = self.read()?;
        if script.list_hang {
            return std::future::pending().await;
        }
        if let Some(error) = &script.list_error {
            return Err(error.to_driver_error());
        }
        Ok(script.existing)
    }
}
