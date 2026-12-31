mod answers;
pub mod bitbucket;
#[cfg(test)]
mod contract;
pub mod github;

use std::fmt;

use async_trait::async_trait;
use serde::Serialize;

use crate::calls::CallError;
use crate::ctx::HostCtx;
use crate::pull::{Method, Pull, PullId};

pub static ALL: &[&dyn GitHost] = &[&bitbucket::Bitbucket, &github::GitHub];

#[async_trait]
pub trait GitHost: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn list_url_domain(&self) -> &'static str;
    async fn list(&self, at: &HostCtx, before: &[Pull]) -> Result<Vec<Pull>, HostError>;
    async fn one(&self, at: &HostCtx, id: &PullId) -> Result<Option<Pull>, HostError>;
    async fn details(&self, at: &HostCtx, pull: &Pull) -> Result<Details, HostError>;
    async fn merge(&self, at: &HostCtx, pull: &Pull, how: MergeHow) -> Result<Merged, HostError>;
    async fn approve(&self, at: &HostCtx, pull: &Pull) -> Result<(), HostError>;
}

impl dyn GitHost {
    pub(crate) async fn list_to_show(
        &self,
        at: &HostCtx,
        before: &[Pull],
    ) -> Result<Vec<Pull>, HostError> {
        let pulls = self.list(at, before).await?.into_iter();
        let shown = pulls.map(|pull| pull.fit_to_show(self.list_url_domain()));
        Ok(shown.collect())
    }

    pub(crate) async fn one_to_show(
        &self,
        at: &HostCtx,
        id: &PullId,
    ) -> Result<Option<Pull>, HostError> {
        let pull = self.one(at, id).await?;
        Ok(pull.map(|pull| pull.fit_to_show(self.list_url_domain())))
    }
}

impl fmt::Debug for dyn GitHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Details {
    pub files: Option<u64>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeHow {
    pub method: Method,
    pub delete_branch: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Merged {
    pub branch_problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    Unreachable(String),
    Refused(String),
    NewCommits,
    Gone,
    TooMany,
    Unknown,
}

const UNCLEAR: &str = "It gave no clear answer.";

impl HostError {
    pub fn of_reading(error: CallError) -> HostError {
        match error {
            CallError::NotConnected => HostError::Unreachable("It is not connected.".to_string()),
            CallError::Unreachable(reason) => HostError::Unreachable(reason),
            CallError::Refused {
                status: Some(429), ..
            } => HostError::TooMany,
            CallError::Refused { said, .. } => HostError::Refused(said),
            CallError::Unknown => HostError::Unreachable(UNCLEAR.to_string()),
        }
    }

    pub fn of_changing(error: CallError) -> HostError {
        match error {
            CallError::Unknown
            | CallError::Refused {
                status: Some(408 | 500..=599),
                ..
            } => HostError::Unknown,
            error => HostError::of_reading(error),
        }
    }

    pub(crate) fn problem(self) -> String {
        match self {
            HostError::Unreachable(why) | HostError::Refused(why) => why,
            HostError::TooMany => {
                "It was asked too often. The Hub tries again in 5 minutes.".to_string()
            }
            HostError::NewCommits | HostError::Gone | HostError::Unknown => UNCLEAR.to_string(),
        }
    }
}

#[cfg(test)]
mod tests;
