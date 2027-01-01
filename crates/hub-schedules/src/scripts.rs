use serde::{Deserialize, Serialize};

mod end;
mod run;
#[cfg(test)]
mod tests;

pub use run::run;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRequest {
    pub id: String,
    pub command: Vec<String>,
    pub cwd: String,
    pub agent_id: String,
    pub seconds: u64,
    #[serde(default)]
    pub ask: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ScriptAnswer {
    Running,
    Over(Over),
    NotStarted(NotStarted),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Over {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotStartedCode {
    CwdNotFound,
    CommandNotFound,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotStarted {
    pub code: NotStartedCode,
    pub why: String,
}

impl NotStarted {
    pub(crate) fn other(why: impl ToString) -> NotStarted {
        NotStarted {
            code: NotStartedCode::Other,
            why: why.to_string(),
        }
    }
}
